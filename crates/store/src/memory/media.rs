use std::cmp::Reverse;

use plumblog_model::{MediaId, PostId, Result, UserId};

use super::{MemoryStore, State, conflict, invalid, next_seq, not_found};
use crate::{Media, MediaQuery, MediaStore, NewMedia, PostStatus, probe_len};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl MediaStore for MemoryStore {
    async fn reserve_upload_bytes(&self, day: i64, bytes: i64, cap: i64) -> Result<bool> {
        if bytes < 0 {
            return Err(invalid(format!("upload bytes {bytes} < 0")));
        }
        self.write(|s| {
            let total = s.upload_usage.get(&day).copied().unwrap_or(0);
            let fits = total.checked_add(bytes).is_some_and(|t| t <= cap);
            if fits {
                s.upload_usage.insert(day, total + bytes);
            }
            Ok(fits)
        })
    }

    async fn release_upload_bytes(&self, day: i64, bytes: i64) -> Result<()> {
        self.write(|s| {
            if let Some(total) = s.upload_usage.get_mut(&day) {
                *total = total.saturating_sub(bytes).max(0);
            }
            Ok(())
        })
    }

    async fn upload_bytes(&self, day: i64) -> Result<i64> {
        Ok(self.read(|s| s.upload_usage.get(&day).copied().unwrap_or(0)))
    }

    async fn create_media(&self, media: NewMedia) -> Result<MediaId> {
        self.write(|s| {
            // The schema's CHECKs.
            if media.bytes < 0 || media.width <= 0 || media.height <= 0 {
                return Err(invalid(format!(
                    "media sizes out of range: bytes {}, {}x{}",
                    media.bytes, media.width, media.height
                )));
            }
            if let Some(u) = media.uploaded_by
                && !s.user_exists(u)
            {
                return Err(invalid(format!("uploader {} does not exist", u.0)));
            }
            if s.media.values().any(|m| m.r2_key == media.r2_key) {
                return Err(conflict(format!(
                    "r2 key {:?} already exists",
                    media.r2_key
                )));
            }
            // UNIQUE (uploaded_by, sha256, stripped): NULL in either column never collides.
            if let (Some(u), Some(h)) = (media.uploaded_by, media.sha256.as_deref())
                && s.media.values().any(|m| {
                    m.uploaded_by == Some(u)
                        && m.sha256.as_deref() == Some(h)
                        && m.stripped == media.stripped
                })
            {
                return Err(
                    conflict(format!("uploader {} already has sha256 {h}", u.0)).at("sha256")
                );
            }
            let id = MediaId(next_seq(&mut s.seq.media));
            s.media.insert(
                id,
                Media {
                    id,
                    r2_key: media.r2_key,
                    mime: media.mime,
                    bytes: media.bytes,
                    width: media.width,
                    height: media.height,
                    alt: media.alt,
                    variants_json: media.variants_json,
                    uploaded_by: media.uploaded_by,
                    created_at: media.created_at,
                    sha256: media.sha256,
                    stripped: media.stripped,
                },
            );
            Ok(id)
        })
    }

    async fn find_media_by_sha256(
        &self,
        uploader: UserId,
        sha256: &str,
        stripped_only: bool,
    ) -> Result<Option<Media>> {
        Ok(self.read(|s| {
            s.media
                .values()
                .filter(|m| m.uploaded_by == Some(uploader) && m.sha256.as_deref() == Some(sha256))
                .filter(|m| m.stripped || !stripped_only)
                .max_by_key(|m| m.stripped)
                .cloned()
        }))
    }

    async fn get_media(&self, id: MediaId) -> Result<Media> {
        self.read(|s| s.media.get(&id).cloned())
            .ok_or_else(|| not_found("media", id.0))
    }

    async fn public_media(&self, id: MediaId) -> Result<Option<Media>> {
        Ok(self.read(|s| {
            (s.on_published(id) || s.on_site(id))
                .then(|| s.media.get(&id).cloned())
                .flatten()
        }))
    }

    async fn list_media(&self, query: MediaQuery) -> Result<Vec<Media>> {
        Ok(self.read(|s| {
            let mut rows: Vec<&Media> = s
                .media
                .values()
                .filter(|m| !query.missing_alt_only || m.alt.is_empty())
                .filter(|m| {
                    query
                        .kinds
                        .is_none_or(|k| k.contains(plumblog_model::media_types::kind_of(&m.mime)))
                })
                .filter(|m| !query.unused_only || s.media_usage(m.id).is_empty())
                .filter(|m| query.before.is_none_or(|b| (m.created_at, m.id) < b))
                .collect();
            rows.sort_by_key(|m| Reverse((m.created_at, m.id)));
            rows.into_iter()
                .take(probe_len(query.limit))
                .cloned()
                .collect()
        }))
    }

    async fn media_by_ids(&self, ids: &[MediaId]) -> Result<Vec<Media>> {
        Ok(self.read(|s| {
            ids.iter()
                .take(crate::MEDIA_BY_IDS_MAX)
                .filter_map(|id| s.media.get(id).cloned())
                .collect()
        }))
    }

    async fn set_media_alt(&self, id: MediaId, alt: &str) -> Result<()> {
        self.write(|s| {
            let m = s
                .media
                .get_mut(&id)
                .ok_or_else(|| not_found("media", id.0))?;
            let changed = m.alt != alt;
            alt.clone_into(&mut m.alt);
            // As D1's media trigger (migration 0039): only an item a reader page shows.
            if changed && s.shown(id) {
                s.bump();
            }
            Ok(())
        })
    }

    async fn media_usage(&self, id: MediaId) -> Result<Vec<PostId>> {
        Ok(self.read(|s| s.media_usage(id)))
    }

    async fn replace_media_variants(&self, id: MediaId, expected: &str, new: &str) -> Result<()> {
        self.write(|s| {
            let m = s
                .media
                .get_mut(&id)
                .ok_or_else(|| not_found("media", id.0))?;
            if m.variants_json != expected {
                return Err(conflict(format!(
                    "media {} variants changed since read",
                    id.0
                )));
            }
            new.clone_into(&mut m.variants_json);
            if m.stripped {
                // As D1: an unmarked row keeps no hash a twin stored while off may hold.
                m.sha256 = None;
            }
            m.stripped = false;
            if s.on_published(id) {
                s.bump();
            }
            Ok(())
        })
    }

    async fn delete_media(&self, id: MediaId) -> Result<String> {
        self.write(|s| {
            if !s.media.contains_key(&id) {
                return Err(not_found("media", id.0));
            }
            // post_media.media_id and posts.cover_media_id are ON DELETE RESTRICT.
            let users = s.media_usage(id);
            if !users.is_empty() {
                return Err(media_in_use(id, &users));
            }
            // media_uploads.media_id is ON DELETE CASCADE.
            s.drop_media_uploads(|u| u.media_id == Some(id));
            Ok(s.media
                .remove(&id)
                .map(|m| m.variants_json)
                .unwrap_or_default())
        })
    }
}

impl State {
    /// Posts using `id` in their body or as cover, ascending, each once.
    fn media_usage(&self, id: MediaId) -> Vec<PostId> {
        let mut ids: Vec<PostId> = self
            .post_media
            .iter()
            .filter(|(_, m)| *m == id)
            .map(|(p, _)| *p)
            .chain(
                self.posts
                    .values()
                    .filter(|p| p.cover_media_id == Some(id))
                    .map(|p| p.id),
            )
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Whether a published post uses `id` (its bytes and sizes are on reader pages).
    /// On a reader page: in or the cover of a published post, or named by a setting or a theme
    /// or plugin option (D1's `MEDIA_SHOWN_*`, `version_rules.rs`).
    fn shown(&self, id: MediaId) -> bool {
        let path = format!("/media/{}/", id.0);
        self.on_published(id)
            || self.settings.values().any(|(v, _)| v.contains(&path))
            || self.options.values().any(|(v, _)| v.contains(&path))
    }

    /// A site image setting names the item (the D1 twin: `ON_SITE`).
    fn on_site(&self, id: MediaId) -> bool {
        let path = format!("/media/{}/", id.0);
        ["site_icon", "site_image", "site_logo", "site_logo_dark"]
            .iter()
            .filter_map(|k| self.settings.get(*k))
            .filter_map(|(v, _)| v.strip_prefix('"')?.strip_suffix('"'))
            .any(|v| format!("{v}/").starts_with(&path))
    }

    fn on_published(&self, id: MediaId) -> bool {
        self.media_usage(id).into_iter().any(|p| {
            self.posts
                .get(&p)
                .is_some_and(|p| p.status == PostStatus::Published)
        })
    }
}

/// The `Conflict` of deleting media that posts still use.
fn media_in_use(id: MediaId, users: &[PostId]) -> plumblog_model::Error {
    let list: Vec<String> = users.iter().map(|p| p.0.to_string()).collect();
    conflict(format!(
        "media {} is used by posts {}; remove it from them first",
        id.0,
        list.join(", ")
    ))
}
