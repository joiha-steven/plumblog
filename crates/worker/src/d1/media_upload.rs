use plumblog_model::{Error, ErrorCode, MediaId, Result, UserId};
use plumblog_store::{MediaUpload, MediaUploadStore, NewMediaUpload, UploadPart, sizes_ok};

use super::{D1Store, Row, bound, flag, int, storage, text};

/// The columns [`read_upload`] reads, as a macro so the statements are literals, not `format!`s.
macro_rules! upload_cols {
    () => {
        "id, user_id, r2_key, r2_upload_id, mime, stored_mime, name, alt, bytes, part_bytes, \
         parts, day, created_at, scrubbed, media_id"
    };
}

fn read_upload(r: &mut Row) -> Result<MediaUpload> {
    Ok(MediaUpload {
        id: r.int()?,
        user: UserId(r.int()?),
        r2_key: r.text()?,
        r2_upload_id: r.text()?,
        mime: r.text()?,
        stored_mime: r.text()?,
        name: r.text()?,
        alt: r.text()?,
        bytes: r.int()?,
        part_bytes: r.int()?,
        parts: r.int()?,
        day: r.int()?,
        created_at: r.int()?,
        scrubbed: r.int()? != 0,
        media_id: r.opt_int()?.map(MediaId),
    })
}

impl MediaUploadStore for D1Store {
    // 1 statement. The schema's CHECKs and FK refuse bad sizes and an unknown user.
    async fn create_media_upload(&self, new: NewMediaUpload) -> Result<i64> {
        if !sizes_ok(&new) {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "upload sizes out of range",
            ));
        }
        let s = self.stmt(
            "create_media_upload",
            "INSERT INTO media_uploads (user_id, r2_key, r2_upload_id, mime, stored_mime, name, \
             alt, bytes, part_bytes, parts, day, created_at, scrubbed) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                bound(new.user.0),
                text(&new.r2_key),
                text(&new.r2_upload_id),
                text(&new.mime),
                text(&new.stored_mime),
                text(&new.name),
                text(&new.alt),
                int(new.bytes)?,
                int(new.part_bytes)?,
                int(new.parts)?,
                int(new.day)?,
                int(new.created_at)?,
                flag(new.scrubbed),
            ],
        )?;
        let r = self.exec(s).await?;
        Self::last_row_id("create_media_upload", &r)
    }

    // 1 query by primary key.
    async fn media_upload(&self, id: i64) -> Result<Option<MediaUpload>> {
        let s = self.stmt(
            "media_upload",
            concat!(
                "SELECT ",
                upload_cols!(),
                " FROM media_uploads WHERE id = ?"
            ),
            &[bound(id)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_upload(&mut r).map(Some),
            None => Ok(None),
        }
    }

    // 1 query on the primary key (upload_id, n), which gives the order.
    async fn media_upload_parts(&self, id: i64) -> Result<Vec<UploadPart>> {
        let s = self.stmt(
            "media_upload_parts",
            "SELECT n, etag, bytes FROM media_upload_parts WHERE upload_id = ? ORDER BY n",
            &[bound(id)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(UploadPart {
                    n: r.int()?,
                    etag: r.text()?,
                    bytes: r.int()?,
                })
            })
            .collect()
    }

    // 1 statement: the insert is skipped unless the upload exists and is not completed, so a
    // part landing after an abort or a completion writes nothing.
    async fn put_media_upload_part(&self, id: i64, part: UploadPart) -> Result<bool> {
        let s = self.stmt(
            "put_media_upload_part",
            "INSERT INTO media_upload_parts (upload_id, n, etag, bytes) SELECT ?1, ?2, ?3, ?4 \
             WHERE EXISTS (SELECT 1 FROM media_uploads WHERE id = ?1 AND media_id IS NULL) \
             ON CONFLICT (upload_id, n) DO UPDATE SET etag = excluded.etag, bytes = excluded.bytes",
            &[bound(id), int(part.n)?, text(&part.etag), int(part.bytes)?],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("put_media_upload_part", &r)? > 0)
    }

    // 1 statement; the FK refuses an unknown item.
    async fn complete_media_upload(&self, id: i64, media: MediaId) -> Result<bool> {
        let s = self.stmt(
            "complete_media_upload",
            "UPDATE media_uploads SET media_id = ?2 WHERE id = ?1 AND media_id IS NULL",
            &[bound(id), bound(media.0)],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("complete_media_upload", &r)? > 0)
    }

    async fn delete_unmarked_media(&self, media: MediaId) -> Result<bool> {
        let s = self.stmt(
            "delete_unmarked_media",
            "DELETE FROM media WHERE id = ?1 \
             AND NOT EXISTS (SELECT 1 FROM media_uploads WHERE media_id = ?1)",
            &[bound(media.0)],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("delete_unmarked_media", &r)? > 0)
    }

    // 1 batch, one transaction: the sum is of the parts the delete removes (ON DELETE CASCADE).
    async fn delete_media_upload(&self, id: i64) -> Result<Option<i64>> {
        let sum = self.stmt(
            "media_upload_stored",
            "SELECT COALESCE(SUM(bytes), 0) AS b FROM media_upload_parts WHERE upload_id = ?",
            &[bound(id)],
        )?;
        let del = self.stmt(
            "delete_media_upload",
            "DELETE FROM media_uploads WHERE id = ? RETURNING id",
            &[bound(id)],
        )?;
        let results = self.batch("delete_media_upload", vec![sum, del]).await?;
        let [sum, del] = results.as_slice() else {
            return Err(storage(
                "delete_media_upload",
                "batch of 2 answered otherwise",
            ));
        };
        if Self::batch_ints("delete_media_upload", del)?.is_empty() {
            return Ok(None);
        }
        let stored = Self::batch_ints("media_upload_stored", sum)?
            .first()
            .and_then(|r| r.get("b").copied())
            .unwrap_or(0);
        Ok(Some(stored))
    }

    // 1 query, a SEARCH on media_uploads_created (created_at, id), which gives the order.
    async fn stale_media_uploads(&self, before: i64, limit: u32) -> Result<Vec<MediaUpload>> {
        let s = self.stmt(
            "stale_media_uploads",
            concat!(
                "SELECT ",
                upload_cols!(),
                " FROM media_uploads WHERE created_at < ? ORDER BY created_at, id LIMIT ?"
            ),
            &[bound(before), bound(i64::from(limit))],
        )?;
        self.rows(s).await?.iter_mut().map(read_upload).collect()
    }

    // 1 query on media's unique r2_key.
    async fn media_id_by_key(&self, r2_key: &str) -> Result<Option<MediaId>> {
        let s = self.stmt(
            "media_id_by_key",
            "SELECT id FROM media WHERE r2_key = ?",
            &[text(r2_key)],
        )?;
        match self.row(s).await? {
            Some(mut r) => r.int().map(|id| Some(MediaId(id))),
            None => Ok(None),
        }
    }
}
