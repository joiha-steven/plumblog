//! Uploads in parts (`media_uploads`, `media_upload_parts`): a file over the single upload's cap
//! while its parts go to an R2 multipart upload (decision 2026-12-07-chunked-upload). The bytes
//! live in R2; these rows hold what the Worker needs to resume, complete or abort it.

use plumblog_model::{MediaId, Result, UserId};

/// A row of `media_uploads`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaUpload {
    pub id: i64,
    /// Only this user sees or touches it. Deleting the user deletes the row.
    pub user: UserId,
    pub r2_key: String,
    /// R2's id of the multipart upload.
    pub r2_upload_id: String,
    /// The type the client declared; checked against the bytes on completion.
    pub mime: String,
    /// The type the item is stored under (`application/octet-stream` for a picture).
    pub stored_mime: String,
    pub name: String,
    pub alt: String,
    /// The whole file, reserved against the daily upload cap on `day`.
    pub bytes: i64,
    pub part_bytes: i64,
    pub parts: i64,
    /// UTC day the bytes were reserved on.
    pub day: i64,
    pub created_at: i64,
    /// The browser said it removed the location before splitting the file (a picture, from the
    /// admin only); the Worker never reads the bytes, so it is the client's word.
    pub scrubbed: bool,
    /// The item, once completed. Deleting the item deletes the row.
    pub media_id: Option<MediaId>,
}

/// A new upload: [`MediaUpload`] without its id and item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewMediaUpload {
    pub user: UserId,
    pub r2_key: String,
    pub r2_upload_id: String,
    pub mime: String,
    pub stored_mime: String,
    pub name: String,
    pub alt: String,
    pub bytes: i64,
    pub part_bytes: i64,
    pub parts: i64,
    pub day: i64,
    pub created_at: i64,
    pub scrubbed: bool,
}

/// A stored part (`media_upload_parts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadPart {
    /// 1-based, as R2 numbers them.
    pub n: i64,
    pub etag: String,
    pub bytes: i64,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait MediaUploadStore {
    /// The new upload's id. `Conflict` on a duplicate `r2_key`; `InvalidInput` for an unknown
    /// user or sizes out of range (`bytes`, `part_bytes`, `parts` > 0, `parts` the ceiling of
    /// `bytes / part_bytes`).
    async fn create_media_upload(&self, new: NewMediaUpload) -> Result<i64>;
    /// `None` for an unknown id. 1 query.
    async fn media_upload(&self, id: i64) -> Result<Option<MediaUpload>>;
    /// The stored parts, ascending by `n`. Empty for an unknown id. 1 query.
    async fn media_upload_parts(&self, id: i64) -> Result<Vec<UploadPart>>;
    /// Records a part, replacing one with the same `n` (a part sent again). `false`, nothing
    /// written, when the upload is gone or already completed. 1 statement.
    async fn put_media_upload_part(&self, id: i64, part: UploadPart) -> Result<bool>;
    /// Marks the upload completed by item `media`, only while it is not: `false` when it is
    /// gone or was completed already. Its part rows stay until the row goes. 1 statement.
    async fn complete_media_upload(&self, id: i64, media: MediaId) -> Result<bool>;
    /// Deletes item `media` only while no upload is marked completed by it, checking and
    /// deleting in one step: deleting a marked item would delete its upload with it. `false`,
    /// nothing deleted, when one is (or there is no such item). 1 statement.
    async fn delete_unmarked_media(&self, media: MediaId) -> Result<bool>;
    /// Deletes the upload and its parts in one batch; the bytes of its stored parts at that
    /// moment, or `None` when there was no such upload (another call deleted it first).
    async fn delete_media_upload(&self, id: i64) -> Result<Option<i64>>;
    /// Up to `limit` uploads created before `before`, completed or not, oldest first: what the
    /// cron cleans. 1 query.
    async fn stale_media_uploads(&self, before: i64, limit: u32) -> Result<Vec<MediaUpload>>;
    /// The item stored under `r2_key`, if any: a completion that lost a race, or whose mark
    /// failed after its item was written, finds the item by it. 1 query.
    async fn media_id_by_key(&self, r2_key: &str) -> Result<Option<MediaId>>;
}

/// Whether `new`'s sizes are consistent (the schema's CHECKs, which both stores apply).
#[must_use]
pub fn sizes_ok(new: &NewMediaUpload) -> bool {
    new.bytes > 0
        && new.part_bytes > 0
        && new.parts > 0
        && new.parts
            == new.bytes.div_euclid(new.part_bytes) + i64::from(new.bytes % new.part_bytes != 0)
}
