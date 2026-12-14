use std::collections::HashMap;

use plumblog_model::{Error, ErrorCode, MediaId, PostId, Result, UserId};
use plumblog_store::{
    Media, MediaQuery, MediaStore, NewMedia, SITE_IMAGE_SETTINGS, SettingsStore, media_in_use,
    settings_naming,
};

use super::{
    D1Store, Failure, GUARD_RETRIES, Row, bound, changed_concurrently, flag, guard, int, not_found,
    opt_int, opt_text, probe_limit, storage, text,
};

pub(super) const MEDIA_COLS: &str = "id, r2_key, mime, bytes, width, height, alt, variants_json, uploaded_by, created_at, \
     sha256, stripped";

/// `find_media_by_sha256`'s filter: ?1 uploader, ?2 hash, ?3 the least `stripped` taken.
const FIND_BY_SHA256: &str =
    "WHERE uploaded_by = ?1 AND sha256 = ?2 AND stripped >= ?3 ORDER BY stripped DESC LIMIT 1";

/// `replace_media_variants`: ?1 id, ?2 the sizes read, ?3 the new ones. A row losing its mark
/// drops its hash: it may share it with a twin stored while anonymity mode was off, and the
/// unique `(uploaded_by, sha256, stripped)` index would refuse the update.
const REPLACE_VARIANTS_SQL: &str = "UPDATE media SET variants_json = ?3, stripped = 0, \
     sha256 = CASE WHEN stripped = 1 THEN NULL ELSE sha256 END \
     WHERE id = ?1 AND variants_json = ?2";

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
             uploaded_by, created_at, sha256, stripped, kind) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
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
                text(plumblog_model::media_types::kind_of(&media.mime).as_str()),
            ],
        )?;
        let r = self.exec(s).await.map_err(sha256_conflict)?;
        Self::last_row_id("create_media", &r).map(MediaId)
    }

    // 1 query, a SEARCH on media_uploader_sha256 (uploaded_by, sha256, stripped), which also
    // gives the order: `stripped >= 1` keeps only stripped rows, `>= 0` takes either.
    async fn find_media_by_sha256(
        &self,
        uploader: UserId,
        sha256: &str,
        stripped_only: bool,
    ) -> Result<Option<Media>> {
        let s = self.stmt(
            "find_media_by_sha256",
            &format!("SELECT {MEDIA_COLS} FROM media {FIND_BY_SHA256}"),
            &[bound(uploader.0), text(sha256), flag(stripped_only)],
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
            &format!(
                "SELECT {MEDIA_COLS} FROM media WHERE id = ?1 AND ({ON_PUBLISHED} OR {ON_SITE})"
            ),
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
                 AND {} \
                 ORDER BY created_at DESC, id DESC LIMIT ?4",
                // A literal built from the fixed kind names, so the planner can use the index.
                q.kinds
                    .map_or_else(|| "1".to_owned(), plumblog_model::media_types::KindSet::sql)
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
        let results = self.batch("set_media_alt", vec![s]).await?;
        if Self::changes("set_media_alt", &results[0])? == 0 {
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
        let s = self.stmt(
            "replace_media_variants",
            REPLACE_VARIANTS_SQL,
            &[bound(id.0), text(expected), text(new)],
        )?;
        let results = self.batch("replace_media_variants", vec![s]).await?;
        if Self::changes("replace_media_variants", &results[0])? == 0 {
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
        // The schema's RESTRICT FKs would refuse a post's use too, but only as a bare FK error;
        // the guard lets us name the posts, and covers settings, which have no key to it. Media
        // neither uses is on no page core draws: no bump.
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
                    let values = self.get_settings(&SITE_IMAGE_SETTINGS).await?;
                    let settings = settings_naming(&values, id);
                    if !users.is_empty() || !settings.is_empty() {
                        return Err(media_in_use(id, &users, &settings));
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

/// SQL true while a site image setting (`SITE_IMAGE_SETTINGS`) names `media.id`: the icon,
/// the social card and the logos show on reader pages, so anonymous readers must be able to
/// fetch them, and deleting one would leave a broken picture there.
macro_rules! on_site {
    () => {
        "EXISTS (SELECT 1 FROM settings WHERE \
         key IN ('site_icon', 'site_image', 'site_logo', 'site_logo_dark') AND \
         instr(CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END || '/', \
               '/media/' || CAST(media.id AS INTEGER) || '/') = 1)"
    };
}
const ON_SITE: &str = on_site!();

/// SQL true while a post uses `media.id` in its body or as cover, or a site image setting
/// names it.
const IN_USE: &str = concat!(
    "EXISTS (SELECT 1 FROM post_media WHERE media_id = media.id) \
     OR EXISTS (SELECT 1 FROM posts WHERE cover_media_id = media.id) OR ",
    on_site!()
);

/// The uploader already has these bytes: `Conflict` on `sha256`, so the upload can tell it
/// from the (random, practically never repeated) `r2_key` clash and answer the winner.
fn sha256_conflict(e: Error) -> Error {
    if e.code == ErrorCode::Conflict && e.detail.contains("media.sha256") {
        e.at("sha256")
    } else {
        e
    }
}

impl D1Store {
    /// `MediaStore::replace_media_variants`, but only while the row still holds `r2_key`, the
    /// original the new size was made from and named after: a clean committed in between moved
    /// the item, and appending this size would put the old name back in a cleaned row.
    /// `MediaCleanConflict` then; `Conflict` when only the sizes changed (re-read and retry).
    /// `stripped`: the new size was stripped with `Mode::All`; when it was not, the row's
    /// `stripped` mark goes to 0 (one file it names may now carry metadata), else it stays.
    pub(crate) async fn replace_media_variants_at(
        &self,
        id: MediaId,
        r2_key: &str,
        expected: &str,
        new: &str,
        stripped: bool,
    ) -> Result<()> {
        let s = self.stmt(
            "replace_media_variants",
            // A row losing its mark drops its hash, as in `replace_media_variants` (d1/media.rs).
            "UPDATE media SET variants_json = ?4, stripped = stripped AND ?5, \
             sha256 = CASE WHEN stripped = 1 AND ?5 = 0 THEN NULL ELSE sha256 END \
             WHERE id = ?1 AND variants_json = ?2 AND r2_key = ?3",
            &[
                bound(id.0),
                text(expected),
                text(r2_key),
                text(new),
                flag(stripped),
            ],
        )?;
        let results = self.batch("replace_media_variants", vec![s]).await?;
        // One row by id; D1's change count adds rows triggers wrote (migration 0039).
        if Self::changes("replace_media_variants", &results[0])? > 0 {
            return Ok(());
        }
        let now = plumblog_store::MediaStore::get_media(self, id).await?;
        Err(if now.r2_key == r2_key {
            Error::new(
                ErrorCode::Conflict,
                format!("media {} variants changed since read", id.0),
            )
        } else {
            Error::new(
                ErrorCode::MediaCleanConflict,
                format!(
                    "media {} was cleaned while the size was added: add it again",
                    id.0
                ),
            )
        })
    }

    /// Images not yet cleaned: the count `GET /api/v1/media/uncleaned` answers (`blog media clean`
    /// sets `stripped`). Files and videos are never counted: their metadata cannot be removed.
    pub(crate) async fn media_uncleaned(&self) -> Result<i64> {
        let s = self.stmt(
            "media_uncleaned",
            "SELECT COUNT(*) FROM media WHERE stripped = 0 AND kind = 'picture'",
            &[],
        )?;
        let mut r = self
            .rows(s)
            .await?
            .pop()
            .ok_or_else(|| storage("media_uncleaned", "no row"))?;
        r.int()
    }
}

#[cfg(test)]
mod tests {
    use super::{FIND_BY_SHA256, MEDIA_COLS, REPLACE_VARIANTS_SQL};
    use rusqlite::Connection;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "sql"))
            .collect();
        files.sort();
        for f in files {
            c.execute_batch(&std::fs::read_to_string(&f).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        }
        c.execute_batch(
            "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
             VALUES (1, 'u', 'u', 'U', 'owner', 0, 0);",
        )
        .unwrap();
        c
    }

    fn insert(c: &Connection, key: &str, stripped: bool) -> rusqlite::Result<usize> {
        c.execute(
            "INSERT INTO media (r2_key, mime, bytes, width, height, uploaded_by, created_at, \
             sha256, stripped) VALUES (?1, 'image/jpeg', 1, 1, 1, 1, 0, 'h', ?2)",
            (key, stripped),
        )
    }

    fn find(c: &Connection, stripped_only: bool) -> Option<String> {
        c.query_row(
            &format!("SELECT r2_key FROM media {FIND_BY_SHA256}"),
            (1, "h", stripped_only),
            |r| r.get(0),
        )
        .ok()
    }

    /// One row per (uploader, sha256, stripped): a stripped copy may share the hash of a row
    /// stored while anonymity mode was off; a second copy of either is refused.
    #[test]
    fn an_uploader_holds_one_row_per_hash_and_stripped_mark() {
        let c = db();
        insert(&c, "off", false).unwrap();
        assert_eq!(
            find(&c, true),
            None,
            "an unstripped row never answers mode on"
        );
        assert_eq!(find(&c, false).as_deref(), Some("off"));
        insert(&c, "on", true).unwrap();
        assert_eq!(find(&c, true).as_deref(), Some("on"));
        assert_eq!(
            find(&c, false).as_deref(),
            Some("on"),
            "the stripped copy first"
        );
        for (key, stripped) in [("off2", false), ("on2", true)] {
            let e = insert(&c, key, stripped).unwrap_err().to_string();
            assert!(e.contains("media.sha256"), "{key}: {e}");
        }
    }

    /// The lookup is a SEARCH on the unique index, its order included (no temp B-tree).
    #[test]
    fn the_hash_lookup_searches_the_unique_index() {
        let c = db();
        let plan: Vec<String> = c
            .prepare(&format!(
                "EXPLAIN QUERY PLAN SELECT {MEDIA_COLS} FROM media {FIND_BY_SHA256}"
            ))
            .unwrap()
            .query_map((1, "h", 1), |r| r.get(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            plan,
            ["SEARCH media USING INDEX media_uploader_sha256 \
                 (uploaded_by=? AND sha256=? AND stripped>?)"],
        );
    }

    /// A stripped copy that gets a size not stripped whole loses its mark and its hash, so it
    /// cannot collide with its twin stored while off; an unmarked row keeps its hash.
    #[test]
    fn a_size_that_clears_the_mark_clears_the_hash() {
        let c = db();
        insert(&c, "off", false).unwrap();
        insert(&c, "on", true).unwrap();
        for id in [1, 2] {
            assert_eq!(
                c.execute(REPLACE_VARIANTS_SQL, (id, "[]", "[1]")).unwrap(),
                1
            );
        }
        let rows: Vec<(String, Option<String>, bool)> = c
            .prepare("SELECT r2_key, sha256, stripped FROM media ORDER BY id")
            .unwrap()
            .query_map((), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            rows,
            [
                ("off".to_owned(), Some("h".to_owned()), false),
                ("on".to_owned(), None, false)
            ]
        );
    }
}
