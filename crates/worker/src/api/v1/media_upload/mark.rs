//! The last step of a completion: marking the upload completed by its item, and taking the item
//! back when that fails (docs/decisions/2026-12-07-chunked-upload.md).

use plumblog_model::{Error, ErrorCode, MediaId, Result};
use plumblog_store::{MediaUpload, MediaUploadStore};
use worker::Bucket;

use super::{delete_object, fail, warn};
use crate::api::Ctx;
use crate::test_hooks::{fail_at, pause};

/// Marks `u` completed by item `id`; `fresh` when this call wrote that item. `Ok`: the upload is
/// completed.
pub(super) async fn mark(
    ctx: &Ctx,
    r2: &Bucket,
    u: &MediaUpload,
    id: MediaId,
    fresh: bool,
) -> Result<()> {
    match write(ctx, u.id, id, fresh).await {
        // A failed mark after this call's item write takes the item back: left unmarked, a
        // DELETE that looked the key up before the item existed would delete the object under it.
        Err(e) if fresh => take_back(ctx, r2, u, id, e).await,
        r => r,
    }
}

async fn write(ctx: &Ctx, upload: i64, id: MediaId, fresh: bool) -> Result<()> {
    fail_at(ctx, "upload:mark", ErrorCode::Storage).await?;
    let wrote = ctx.store.complete_media_upload(upload, id).await?;
    fail_at(ctx, "upload:mark_answer", ErrorCode::Storage).await?;
    if !wrote && fresh && ctx.store.media_upload(upload).await?.is_none() {
        return Err(Error::new(
            ErrorCode::NotFound,
            format!("media upload {upload} was aborted"),
        ));
    }
    Ok(())
}

/// Takes back the item of a completion whose mark failed with `e`, or whose upload was aborted
/// (by its uploader or the cron) while it merged. `Ok` when the upload turns out to be marked
/// with the item after all (the write landed though its answer was lost, or another completion
/// marked it): the check and the delete are one statement, because deleting a marked item also
/// deletes its upload, and then its object, under a caller already told it succeeded. An aborted
/// upload's object goes too. An upload still open keeps it: R2 cannot merge those parts a second
/// time, so without the object the upload could never finish, and with it the next complete
/// writes the item again. The upload's row is read after the item is gone, so an abort at the
/// same moment either is seen here or finds no item and deletes the object itself. Otherwise
/// `e`: 404 for an aborted upload, as for any upload that is gone, or the mark's own error.
async fn take_back(ctx: &Ctx, r2: &Bucket, u: &MediaUpload, id: MediaId, e: Error) -> Result<()> {
    let rid = ctx.request_id.as_str();
    warn(
        rid,
        u.id,
        format_args!("mark failed ({e}): taking media {} back", id.0),
    );
    pause(ctx, "upload:before_undo").await;
    match ctx.store.delete_unmarked_media(id).await {
        Ok(true) => {}
        Ok(false) => {
            warn(
                rid,
                u.id,
                format_args!("media {} is marked, completed", id.0),
            );
            return Ok(());
        }
        // The row stays (and so must its bytes): the next complete finds it by its key.
        Err(d) => {
            fail(rid, u.id, format_args!("media {} kept: {d}", id.0));
            return Err(e);
        }
    }
    if e.code == ErrorCode::NotFound || aborted(ctx, u).await {
        delete_object(r2, rid, u).await;
    }
    Err(e)
}

/// Whether the upload's row is gone. Read twice, since a wrong "no" can strand the object: the
/// cron finds only rows, and `blog media clean` only items.
async fn aborted(ctx: &Ctx, u: &MediaUpload) -> bool {
    let mut row = read(ctx, u.id).await;
    if row.is_err() {
        row = read(ctx, u.id).await;
    }
    match row {
        Ok(row) => row.is_none(),
        // Kept: usually the row is there and still names it. If not, only this line does.
        Err(d) => {
            let rid = ctx.request_id.as_str();
            let why = format_args!("possible orphan {} kept, upload unread: {d}", u.r2_key);
            fail(rid, u.id, why);
            false
        }
    }
}

async fn read(ctx: &Ctx, upload: i64) -> Result<Option<MediaUpload>> {
    fail_at(ctx, "upload:undo_read", ErrorCode::Storage).await?;
    ctx.store.media_upload(upload).await
}
