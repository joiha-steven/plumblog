//! The media catalogue (`media`). Bytes live in R2.

use plumblog_model::logo::media_id;
use plumblog_model::{Error, ErrorCode, MediaId, PostId, Result, UserId};

/// The settings whose media the site shows itself: public to readers, and in use while named.
pub const SITE_IMAGE_SETTINGS: [&str; 4] =
    ["site_icon", "site_image", "site_logo", "site_logo_dark"];

/// Those of [`SITE_IMAGE_SETTINGS`] naming media `id`; `values` are their stored JSON, in that
/// order (`SettingsStore::get_settings`).
#[must_use]
pub fn settings_naming(values: &[Option<String>], id: MediaId) -> Vec<&'static str> {
    let mut found = Vec::new();
    for (key, value) in SITE_IMAGE_SETTINGS.into_iter().zip(values) {
        let path = value
            .as_deref()
            .and_then(|v| v.strip_prefix('"')?.strip_suffix('"'));
        if path.and_then(media_id) == Some(id.0) {
            found.push(key);
        }
    }
    found
}

/// The `Conflict` of deleting media that posts or site image settings still use.
#[must_use]
pub fn media_in_use(id: MediaId, posts: &[PostId], settings: &[&str]) -> Error {
    let mut by = String::new();
    for p in posts {
        by.push_str(if by.is_empty() { "posts " } else { ", " });
        by.push_str(&p.0.to_string());
    }
    for (i, key) in settings.iter().enumerate() {
        by.push_str(match (i, by.is_empty()) {
            (0, true) => "settings ",
            (0, false) => " and settings ",
            _ => ", ",
        });
        by.push_str(key);
    }
    Error::new(
        ErrorCode::Conflict,
        format!("media {} is used by {by}; remove it from them first", id.0),
    )
}

/// A row of `media`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Media {
    pub id: MediaId,
    pub r2_key: String,
    pub mime: String,
    pub bytes: i64,
    /// Pixels. **Only meaningful for a picture** (`media_types::kind_of(&mime)`): a file or video
    /// row holds the sentinel 1 x 1 its CHECKs need, so every reader checks the kind first.
    pub width: i64,
    pub height: i64,
    /// `""` = missing description.
    pub alt: String,
    /// JSON the store never parses.
    pub variants_json: String,
    /// `None` once the uploader is deleted.
    pub uploaded_by: Option<UserId>,
    pub created_at: i64,
    /// Lowercase hex SHA-256 of the original, when the upload sent one; `None` is never
    /// matched by [`MediaStore::find_media_by_sha256`].
    pub sha256: Option<String>,
    /// Every file the row names was stripped of all metadata by the server (anonymity mode's
    /// `image_strip::Mode::All`). Only the server sets it, never guessed from a file name.
    pub stripped: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewMedia {
    pub r2_key: String,
    pub mime: String,
    /// `>= 0`, else `InvalidInput`.
    pub bytes: i64,
    /// `> 0`, else `InvalidInput`; 1 for a file or video (sentinel, see [`Media::width`]).
    pub width: i64,
    /// `> 0`, else `InvalidInput`; 1 for a file or video.
    pub height: i64,
    pub alt: String,
    pub variants_json: String,
    pub uploaded_by: Option<UserId>,
    pub created_at: i64,
    /// Unique per uploader (see [`MediaStore::create_media`]).
    pub sha256: Option<String>,
    /// See [`Media::stripped`]: true only for an upload stripped with anonymity mode on.
    pub stripped: bool,
}

/// Most ids [`MediaStore::media_by_ids`] reads in its one query (D1 binds at most 100 values).
pub const MEDIA_BY_IDS_MAX: usize = 90;

/// One page of the media library, newest first (`created_at` DESC, id DESC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaQuery {
    /// Keyset cursor: `(created_at, id)` of the last item of the previous page; the page
    /// starts strictly after it.
    pub before: Option<(i64, MediaId)>,
    /// Only items with `alt == ""`.
    pub missing_alt_only: bool,
    /// Only items no post uses, in its body or as cover (see `MediaStore::media_usage`).
    pub unused_only: bool,
    /// Only these kinds (`None`: all). The D1 store walks the `(kind, created_at, id)` index.
    pub kinds: Option<plumblog_model::media_types::KindSet>,
    /// Capped at [`crate::MAX_PAGE`] + 1: a page plus the probe row for "is there more".
    pub limit: u32,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait MediaStore {
    /// `Conflict` on a duplicate `r2_key`; `Conflict` on field `sha256` when the uploader
    /// already has an item with that `sha256` and `stripped` (two identical uploads at once: the loser reads
    /// the winner with [`Self::find_media_by_sha256`]); `InvalidInput` on bad sizes or a
    /// missing uploader.
    async fn create_media(&self, media: NewMedia) -> Result<MediaId>;
    /// The uploader's item whose `sha256` is this, if any; with `stripped_only` only one marked
    /// [`Media::stripped`], else either, a stripped one first. An uploader holds at most one
    /// item per (`sha256`, `stripped`): a copy stripped under anonymity mode may share the hash
    /// of one stored before it. 1 query.
    async fn find_media_by_sha256(
        &self,
        uploader: UserId,
        sha256: &str,
        stripped_only: bool,
    ) -> Result<Option<Media>>;
    /// `NotFound`.
    async fn get_media(&self, id: MediaId) -> Result<Media>;
    /// The item when a reader can see it: a `published` post or page uses it in its body
    /// (`SavePost::media_ids`) or as cover. `None` for unknown or unused media and for media
    /// used only by drafts, scheduled or trashed posts, alike, so a caller cannot tell them
    /// apart. "Published" is the reader's own test (status alone). One read.
    async fn public_media(&self, id: MediaId) -> Result<Option<Media>>;
    async fn list_media(&self, query: MediaQuery) -> Result<Vec<Media>>;
    /// The items with these ids, any order; unknown ids are skipped. 1 query for at most
    /// [`MEDIA_BY_IDS_MAX`] ids (more are ignored: callers only warn about the first ones).
    async fn media_by_ids(&self, ids: &[MediaId]) -> Result<Vec<Media>>;
    /// `NotFound`. Bumps the content version (alt text shows on reader pages).
    async fn set_media_alt(&self, id: MediaId, alt: &str) -> Result<()>;
    /// Posts that use the item in their body (`SavePost::media_ids`) or as cover, any
    /// status including trashed; ascending, each once. Empty for unknown media.
    async fn media_usage(&self, id: MediaId) -> Result<Vec<PostId>>;
    /// Sets `variants_json` to `new` only while it still is `expected`, the text the caller
    /// read: R2 and D1 share no transaction, so two sizes added at once each read, append and
    /// swap, and the loser re-reads instead of dropping the winner's size. `NotFound`;
    /// `Conflict` when the row changed since. Bumps the content version only when a
    /// published post uses the item (sizes are in reader `srcset`s). Clears
    /// [`Media::stripped`]: nothing here says the new size was stripped. A row that loses the
    /// mark loses its `sha256` too, so it never collides with an unstripped twin.
    async fn replace_media_variants(&self, id: MediaId, expected: &str, new: &str) -> Result<()>;
    /// `NotFound`. `Conflict` while any post uses it (see `media_usage`) or a site image
    /// setting names it ([`SITE_IMAGE_SETTINGS`]); the detail lists them and nothing is deleted.
    /// Never bumps the content version: media neither uses is on no page core draws. Returns
    /// the deleted row's `variants_json` as it was at the delete, so a size added after the
    /// caller's read still has its object removed.
    async fn delete_media(&self, id: MediaId) -> Result<String>;
    /// Adds `bytes` to UTC day `day`'s upload total (`upload_usage`) only while the total
    /// stays at or under `cap`; `false` (nothing changed) when it would pass it. One statement,
    /// so two uploads at once can never both fit where only one does. `InvalidInput` for a
    /// negative `bytes`.
    async fn reserve_upload_bytes(&self, day: i64, bytes: i64, cap: i64) -> Result<bool>;
    /// Takes back a reservation whose upload failed: subtracts `bytes` from day `day`, never
    /// below 0. One statement; an unknown day changes nothing.
    async fn release_upload_bytes(&self, day: i64, bytes: i64) -> Result<()>;
    /// Bytes reserved on day `day` (0 for a day with none).
    async fn upload_bytes(&self, day: i64) -> Result<i64>;
}
