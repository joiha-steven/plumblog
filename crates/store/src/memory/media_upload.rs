use plumblog_model::{MediaId, Result};

use super::{MemoryStore, State, conflict, invalid, next_seq};
use crate::{MediaStore, MediaUpload, MediaUploadStore, NewMediaUpload, UploadPart, sizes_ok};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl MediaUploadStore for MemoryStore {
    async fn create_media_upload(&self, new: NewMediaUpload) -> Result<i64> {
        self.write(|s| {
            if !sizes_ok(&new) {
                return Err(invalid(format!(
                    "upload sizes out of range: bytes {}, part {}, parts {}",
                    new.bytes, new.part_bytes, new.parts
                )));
            }
            if !s.user_exists(new.user) {
                return Err(invalid(format!("uploader {} does not exist", new.user.0)));
            }
            if s.media_uploads.values().any(|u| u.r2_key == new.r2_key) {
                return Err(conflict(format!(
                    "upload r2 key {:?} already exists",
                    new.r2_key
                )));
            }
            let id = next_seq(&mut s.seq.media_uploads);
            s.media_uploads.insert(
                id,
                MediaUpload {
                    id,
                    user: new.user,
                    r2_key: new.r2_key,
                    r2_upload_id: new.r2_upload_id,
                    mime: new.mime,
                    stored_mime: new.stored_mime,
                    name: new.name,
                    alt: new.alt,
                    bytes: new.bytes,
                    part_bytes: new.part_bytes,
                    parts: new.parts,
                    day: new.day,
                    created_at: new.created_at,
                    scrubbed: new.scrubbed,
                    media_id: None,
                },
            );
            Ok(id)
        })
    }

    async fn media_upload(&self, id: i64) -> Result<Option<MediaUpload>> {
        Ok(self.read(|s| s.media_uploads.get(&id).cloned()))
    }

    async fn media_upload_parts(&self, id: i64) -> Result<Vec<UploadPart>> {
        Ok(self.read(|s| {
            s.upload_parts
                .range((id, i64::MIN)..=(id, i64::MAX))
                .map(|(_, p)| p.clone())
                .collect()
        }))
    }

    async fn put_media_upload_part(&self, id: i64, part: UploadPart) -> Result<bool> {
        self.write(|s| {
            let open = s
                .media_uploads
                .get(&id)
                .is_some_and(|u| u.media_id.is_none());
            if !open {
                return Ok(false);
            }
            if part.n < 1 || part.bytes < 0 {
                return Err(invalid(format!("part {} of {} bytes", part.n, part.bytes)));
            }
            s.upload_parts.insert((id, part.n), part);
            Ok(true)
        })
    }

    async fn complete_media_upload(&self, id: i64, media: MediaId) -> Result<bool> {
        self.write(|s| {
            if !s.media.contains_key(&media) {
                return Err(invalid(format!("media {} does not exist", media.0)));
            }
            match s.media_uploads.get_mut(&id) {
                Some(u) if u.media_id.is_none() => {
                    u.media_id = Some(media);
                    Ok(true)
                }
                _ => Ok(false),
            }
        })
    }

    async fn delete_unmarked_media(&self, media: MediaId) -> Result<bool> {
        let kept = self.write(|s| {
            Ok(!s.media.contains_key(&media)
                || s.media_uploads.values().any(|u| u.media_id == Some(media)))
        })?;
        if kept {
            return Ok(false);
        }
        self.delete_media(media).await.map(|_| true)
    }

    async fn delete_media_upload(&self, id: i64) -> Result<Option<i64>> {
        self.write(|s| {
            if s.media_uploads.remove(&id).is_none() {
                return Ok(None);
            }
            let stored = s
                .upload_parts
                .range((id, i64::MIN)..=(id, i64::MAX))
                .map(|(_, p)| p.bytes)
                .sum();
            s.upload_parts.retain(|(u, _), _| *u != id);
            Ok(Some(stored))
        })
    }

    async fn stale_media_uploads(&self, before: i64, limit: u32) -> Result<Vec<MediaUpload>> {
        Ok(self.read(|s| {
            let mut old: Vec<MediaUpload> = s
                .media_uploads
                .values()
                .filter(|u| u.created_at < before)
                .cloned()
                .collect();
            old.sort_by_key(|u| (u.created_at, u.id));
            old.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            old
        }))
    }

    async fn media_id_by_key(&self, r2_key: &str) -> Result<Option<MediaId>> {
        Ok(self.read(|s| s.media.values().find(|m| m.r2_key == r2_key).map(|m| m.id)))
    }
}

impl State {
    /// Deletes the uploads `which` picks and their parts (the schema's ON DELETE CASCADE).
    pub(super) fn drop_media_uploads(&mut self, which: impl Fn(&MediaUpload) -> bool) {
        let gone: Vec<i64> = self
            .media_uploads
            .values()
            .filter(|u| which(u))
            .map(|u| u.id)
            .collect();
        for id in gone {
            self.media_uploads.remove(&id);
            self.upload_parts.retain(|(u, _), _| *u != id);
        }
    }
}
