use std::collections::HashMap;

use plumblog_model::{Error, ErrorCode, MediaId, PostId, Result, UserId};
use plumblog_store::{Media, MediaQuery, MediaStore, NewMedia};

use super::{
    D1Store, Failure, GUARD_RETRIES, Row, bound, bump_if, changed_concurrently, flag, guard, int,
    not_found, opt_int, opt_text, probe_limit, storage, text,
};

pub(super) const MEDIA_COLS: &str = "id, r2_key, mime, bytes, width, height, alt, variants_json, uploaded_by, created_at, \
     sha256, stripped";

pub(super) fn read_media(r: &mut Row) -> Result<Media> {
    Ok(Media {
        id: MediaId(r.int()?),
        r2_key: r.text()?,
        mime: r.text()?,
        bytes: r.int()?,
        width: r.int()?,
        height: r.int()?,
        alt: r.text()?,
        variants_json: r.text()?,
        uploaded_by: r.opt_int()?.map(UserId),
        created_at: r.int()?,
        sha256: r.opt_text()?,
        stripped: r.int()? != 0,
    })
}

impl MediaStore for D1Store {
    // 1 statement: the insert is skipped and the update's WHERE fails when the total would
    // pass the cap, so concurrent uploads cannot both slip under it.
    async fn reserve_upload_bytes(&self, day: i64, bytes: i64, cap: i64) -> Result<bool> {
        if bytes < 0 {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                format!("upload bytes {bytes} < 0"),
            ));
        }
        let s = self.stmt(
            "reserve_upload_bytes",
            "INSERT INTO upload_usage (day, bytes) SELECT ?1, ?2 WHERE ?2 <= ?3 \
             ON CONFLICT(day) DO UPDATE SET bytes = bytes + excluded.bytes \
             WHERE upload_usage.bytes + excluded.bytes <= ?3",
            &[int(day)?, int(bytes)?, bound(cap)],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("reserve_upload_bytes", &r)? > 0)
    }

    // 1 statement.
    async fn release_upload_bytes(&self, day: i64, bytes: i64) -> Result<()> {
        let s = self.stmt(
            "release_upload_bytes",
            "UPDATE upload_usage SET bytes = MAX(0, bytes - ?2) WHERE day = ?1",
            &[bound(day), bound(bytes)],
        )?;
        self.exec(s).await.map(drop)
    }

    // 1 query.
    async fn upload_bytes(&self, day: i64) -> Result<i64> {
        let s = self.stmt(
            "upload_bytes",
            "SELECT bytes FROM upload_usage WHERE day = ?",
            &[bound(day)],
        )?;
        match self.row(s).await? {
            Some(mut r) => r.int(),
            None => Ok(0),
        }
    }

    async fn create_media(&self, media: NewMedia) -> Result<MediaId> {
        // The schema's CHECKs reject bad sizes (InvalidInput), its FK a missing uploader.
        let s = self.stmt(
            "create_media",
            "INSERT INTO media (r2_key, mime, bytes, width, height, alt, variants_json, \
             uploaded_by, created_at, sha256, stripped) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                text(&media.r2_key),
                text(&media.mime),
                int(media.bytes)?,
                int(media.width)?,
                int(media.height)?,
                text(&media.alt),
                text(&media.variants_json),
                opt_int(media.uploaded_by.map(|u| u.0))?,
                int(media.created_at)?,
                opt_text(media.sha256.as_deref()),
                flag(media.stripped),
            ],
        )?;
        let r = self.exec(s).await.map_err(sha256_conflict)?;
        Self::last_row_id("create_media", &r).map(MediaId)
    }

    // 1 query, on media_uploader_sha256.
    async fn find_media_by_sha256(&self, uploader: UserId, sha256: &str) -> Result<Option<Media>> {
        let s = self.stmt(
            "find_media_by_sha256",
            &format!("SELECT {MEDIA_COLS} FROM media WHERE uploaded_by = ? AND sha256 = ?"),
            &[bound(uploader.0), text(sha256)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_media(&mut r).map(Some),
            None => Ok(None),
        }
    }

    // 1 query.
    async fn get_media(&self, id: MediaId) -> Result<Media> {
        let s = self.stmt(
            "get_media",
            &format!("SELECT {MEDIA_COLS} FROM media WHERE id = ?"),
            &[bound(id.0)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_media(&mut r),
            None => Err(not_found("media", id.0)),
        }
    }

    // 1 query: the row and the reader test together, by primary key, `post_media_media` and
    // `posts_cover`.
    async fn public_media(&self, id: MediaId) -> Result<Option<Media>> {
        let s = self.stmt(
            "public_media",
            &format!("SELECT {MEDIA_COLS} FROM media WHERE id = ?1 AND ({ON_PUBLISHED})"),
            &[bound(id.0)],
        )?;
        self.row(s)
            .await?
            .map(|mut r| read_media(&mut r))
            .transpose()
    }

    // 1 query.
    async fn list_media(&self, q: MediaQuery) -> Result<Vec<Media>> {
        let (at, id) = match q.before {
            Some((at, id)) => (bound(at), bound(id.0)),
            None => (
                worker::wasm_bindgen::JsValue::NULL,
                worker::wasm_bindgen::JsValue::NULL,
            ),
        };
        let s = self.stmt(
            "list_media",
            &format!(
                "SELECT {MEDIA_COLS} FROM media \
                 WHERE (?1 = 0 OR alt = '') AND (?2 IS NULL OR (created_at, id) < (?2, ?3)) \
                 AND (?5 = 0 OR NOT ({IN_USE})) \
                 ORDER BY created_at DESC, id DESC LIMIT ?4"
            ),
            &[
                flag(q.missing_alt_only),
                at,
                id,
                probe_limit(q.limit),
                flag(q.unused_only),
            ],
        )?;
        self.rows(s).await?.iter_mut().map(read_media).collect()
    }

    // 1 query (publishing save: are the post's images sized).
    async fn media_by_ids(&self, ids: &[MediaId]) -> Result<Vec<Media>> {
        let ids = &ids[..ids.len().min(plumblog_store::MEDIA_BY_IDS_MAX)];
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; ids.len()].join(",");
        let s = self.stmt(
            "media_by_ids",
            &format!("SELECT {MEDIA_COLS} FROM media WHERE id IN ({marks})"),
            &ids.iter().map(|i| bound(i.0)).collect::<Vec<_>>(),
        )?;
        self.rows(s).await?.iter_mut().map(read_media).collect()
    }

    async fn set_media_alt(&self, id: MediaId, alt: &str) -> Result<()> {
        let s = self.stmt(
            "set_media_alt",
            "UPDATE media SET alt = ? WHERE id = ?",
            &[text(alt), bound(id.0)],
        )?;
        let bump = bump_if(
            self,
            "EXISTS (SELECT 1 FROM media WHERE id = ?)",
            &[bound(id.0)],
        )?;
        let results = self.batch("set_media_alt", vec![bump, s]).await?;
        if Self::changes("set_media_alt", &results[1])? == 0 {
            return Err(not_found("media", id.0));
        }
        Ok(())
    }

    // 1 query (media details "used in").
    async fn media_usage(&self, id: MediaId) -> Result<Vec<PostId>> {
        let s = self.stmt(
            "media_usage",
            "SELECT post_id FROM post_media WHERE media_id = ?1 \
             UNION SELECT id FROM posts WHERE cover_media_id = ?1 ORDER BY 1",
            &[bound(id.0)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| r.int().map(PostId))
            .collect()
    }

    async fn replace_media_variants(&self, id: MediaId, expected: &str, new: &str) -> Result<()> {
        // Sizes are in reader `srcset`s only where a published post uses the item.
        let bump = bump_if(
            self,
            &format!(
                "EXISTS (SELECT 1 FROM media WHERE id = ?1 AND variants_json = ?2) \
                 AND ({ON_PUBLISHED})"
            ),
            &[bound(id.0), text(expected)],
        )?;
        let s = self.stmt(
            "replace_media_variants",
            "UPDATE media SET variants_json = ?3, stripped = 0 WHERE id = ?1 AND variants_json = ?2",
            &[bound(id.0), text(expected), text(new)],
        )?;
        let results = self.batch("replace_media_variants", vec![bump, s]).await?;
        if Self::changes("replace_media_variants", &results[1])? == 0 {
            // Gone, or changed since the caller read it: one read tells which.
            self.get_media(id).await?;
            return Err(Error::new(
                ErrorCode::Conflict,
                format!("media {} variants changed since read", id.0),
            ));
        }
        Ok(())
    }

    async fn delete_media(&self, id: MediaId) -> Result<String> {
        // The schema's RESTRICT FKs would refuse too, but only as a bare FK error; the guard
        // lets us name the posts. Unused media is on no reader page: no bump.
        for _ in 0..GUARD_RETRIES {
            let unused = guard(
                self,
                "delete_media_unused",
                &format!("NOT ({})", IN_USE.replace("media.id", "?1")),
                &[bound(id.0)],
            )?;
            let del = self.stmt(
                "delete_media",
                "DELETE FROM media WHERE id = ? RETURNING variants_json",
                &[bound(id.0)],
            )?;
            match self.batch_guarded("delete_media", vec![unused, del]).await {
                Ok(results) => {
                    let rows: Vec<HashMap<String, String>> = results[1]
                        .results()
                        .map_err(|e| storage("delete_media", &e.to_string()))?;
                    return match rows.into_iter().next() {
                        Some(mut r) => Ok(r.remove("variants_json").unwrap_or_default()),
                        None => Err(not_found("media", id.0)),
                    };
                }
                Err(Failure::Guard) => {
                    let users = self.media_usage(id).await?;
                    if !users.is_empty() {
                        return Err(media_in_use(id, &users));
                    }
                    // Freed between the batch and the read: try again.
                }
                Err(Failure::Error(e)) => return Err(e),
            }
        }
        Err(changed_concurrently("delete_media"))
    }
}

/// SQL true while a published post uses media `?1` in its body or as cover.
pub(super) const ON_PUBLISHED: &str = "EXISTS (SELECT 1 FROM post_media pm JOIN posts p ON p.id = pm.post_id \
     WHERE pm.media_id = ?1 AND p.status = 'published') \
     OR EXISTS (SELECT 1 FROM posts WHERE cover_media_id = ?1 AND status = 'published')";

/// SQL true while a post uses `media.id` in its body or as cover.
const IN_USE: &str = "EXISTS (SELECT 1 FROM post_media WHERE media_id = media.id) \
     OR EXISTS (SELECT 1 FROM posts WHERE cover_media_id = media.id)";

/// The `Conflict` of deleting media that posts still use.
fn media_in_use(id: MediaId, users: &[PostId]) -> Error {
    let list: Vec<String> = users.iter().map(|p| p.0.to_string()).collect();
    Error::new(
        ErrorCode::Conflict,
        format!(
            "media {} is used by posts {}; remove it from them first",
            id.0,
            list.join(", ")
        ),
    )
}

/// The uploader already has these bytes: `Conflict` on `sha256`, so the upload can tell it
/// from the (random, practically never repeated) `r2_key` clash and answer the winner.
fn sha256_conflict(e: Error) -> Error {
    if e.code == ErrorCode::Conflict && e.detail.contains("media.sha256") {
        e.at("sha256")
    } else {
        e
    }
}
