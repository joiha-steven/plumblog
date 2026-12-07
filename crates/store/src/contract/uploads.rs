//! Uploads in parts (`media_uploads`, `media_upload_parts`).

use plumblog_model::{ErrorCode, UserId};

use super::kit::{ADMIN, Check, T0, eq, fails, media, ok, that, user};
use crate::{NewMediaUpload, Store, UploadPart};

fn upload(user: UserId, key: &str, created_at: i64) -> NewMediaUpload {
    NewMediaUpload {
        user,
        r2_key: key.to_owned(),
        r2_upload_id: format!("r2-{key}"),
        mime: "image/jpeg".to_owned(),
        stored_mime: "application/octet-stream".to_owned(),
        name: "big.jpg".to_owned(),
        alt: "A hill".to_owned(),
        bytes: 25,
        part_bytes: 10,
        parts: 3,
        day: 7,
        created_at,
        scrubbed: true,
    }
}

fn part(n: i64, etag: &str, bytes: i64) -> UploadPart {
    UploadPart {
        n,
        etag: etag.to_owned(),
        bytes,
    }
}

/// Create, read, parts replaced by number, completion once, the cron's listing, and the
/// cascades from the item and the user.
pub async fn media_uploads_round_trip<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let v = user(db, "bob").await?;
    let id = ok("create", db.create_media_upload(upload(u, "k1", T0)).await)?;
    let got = ok("get", db.media_upload(id).await)?.ok_or("upload missing")?;
    eq!(
        "fields",
        (
            got.user,
            got.r2_key.as_str(),
            got.r2_upload_id.as_str(),
            got.mime.as_str(),
            got.stored_mime.as_str(),
            got.name.as_str(),
            got.alt.as_str(),
            (
                got.bytes,
                got.part_bytes,
                got.parts,
                got.day,
                got.created_at
            ),
            got.scrubbed,
            got.media_id,
        ),
        (
            u,
            "k1",
            "r2-k1",
            "image/jpeg",
            "application/octet-stream",
            "big.jpg",
            "A hill",
            (25, 10, 3, 7, T0),
            true,
            None,
        ),
    )?;
    eq!(
        "unknown id",
        ok("get", db.media_upload(id + 1000).await)?,
        None
    )?;
    fails(
        "same key",
        db.create_media_upload(upload(v, "k1", T0)).await,
        ErrorCode::Conflict,
    )?;
    let mut bad = upload(u, "k2", T0);
    bad.parts = 2;
    fails(
        "parts not the ceiling of bytes / part_bytes",
        db.create_media_upload(bad).await,
        ErrorCode::InvalidInput,
    )?;
    fails(
        "unknown user",
        db.create_media_upload(upload(UserId(v.0 + 1000), "k3", T0))
            .await,
        ErrorCode::InvalidInput,
    )?;

    eq!(
        "no parts yet",
        ok("parts", db.media_upload_parts(id).await)?,
        vec![]
    )?;
    let put = |n, etag, bytes| db.put_media_upload_part(id, part(n, etag, bytes));
    that("part 2", ok("put", put(2, "e2", 10).await)?)?;
    that("part 1", ok("put", put(1, "e1", 10).await)?)?;
    that("part 2 again", ok("put", put(2, "e2b", 10).await)?)?;
    eq!(
        "parts ascending, the repeat replaced",
        ok("parts", db.media_upload_parts(id).await)?,
        vec![part(1, "e1", 10), part(2, "e2b", 10)],
    )?;
    that(
        "a part of no upload is not written",
        !ok(
            "put",
            db.put_media_upload_part(id + 1000, part(1, "x", 10)).await,
        )?,
    )?;

    Ok(())
}

/// The cron's listing, completion once, and the cascade from the item.
pub async fn media_uploads_complete_and_stale<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let v = user(db, "bob").await?;
    let id = ok("create", db.create_media_upload(upload(u, "k1", T0)).await)?;
    let put = |n, etag, bytes| db.put_media_upload_part(id, part(n, etag, bytes));
    that("part 1", ok("put", put(1, "e1", 10).await)?)?;
    let later = ok(
        "create",
        db.create_media_upload(upload(v, "k4", T0 + 5)).await,
    )?;
    let ids = |list: Vec<crate::MediaUpload>| list.iter().map(|x| x.id).collect::<Vec<_>>();
    eq!(
        "stale: older only",
        ids(ok("stale", db.stale_media_uploads(T0 + 1, 10).await)?),
        vec![id]
    )?;
    eq!(
        "stale: oldest first",
        ids(ok("stale", db.stale_media_uploads(T0 + 6, 10).await)?),
        vec![id, later]
    )?;
    eq!(
        "stale: limited",
        ids(ok("stale", db.stale_media_uploads(T0 + 6, 1).await)?),
        vec![id]
    )?;

    let mut m = media("k1", T0);
    m.uploaded_by = Some(u);
    let mid = ok("create_media", db.create_media(m).await)?;
    eq!(
        "item by key",
        ok("by key", db.media_id_by_key("k1").await)?,
        Some(mid)
    )?;
    eq!(
        "no item by key",
        ok("by key", db.media_id_by_key("nope").await)?,
        None
    )?;
    that(
        "complete",
        ok("complete", db.complete_media_upload(id, mid).await)?,
    )?;
    that(
        "complete again",
        !ok("complete", db.complete_media_upload(id, mid).await)?,
    )?;
    that(
        "complete of no upload",
        !ok("complete", db.complete_media_upload(id + 1000, mid).await)?,
    )?;
    eq!(
        "completed",
        ok("get", db.media_upload(id).await)?.and_then(|x| x.media_id),
        Some(mid),
    )?;
    that(
        "a part after completion is not written",
        !ok("put", put(3, "e3", 5).await)?,
    )?;
    that(
        "a marked item is not taken back",
        !ok("unmarked", db.delete_unmarked_media(mid).await)?,
    )?;
    eq!(
        "and its upload stays",
        ok("get", db.media_upload(id).await)?.and_then(|x| x.media_id),
        Some(mid),
    )?;
    ok("delete_media", db.delete_media(mid).await)?;
    that(
        "no item to take back",
        !ok("unmarked", db.delete_unmarked_media(mid).await)?,
    )?;
    eq!(
        "the item's upload goes with it",
        ok("get", db.media_upload(id).await)?,
        None
    )?;
    eq!(
        "and its parts",
        ok("parts", db.media_upload_parts(id).await)?,
        vec![]
    )?;

    Ok(())
}

/// Delete gives back what was stored, once; the user's uploads go with the user.
pub async fn media_uploads_delete_and_cascade<S: Store>(db: &S) -> Check {
    let _ = user(db, "alice").await?;
    let v = user(db, "bob").await?;
    let later = ok("create", db.create_media_upload(upload(v, "k4", T0)).await)?;
    that(
        "part 3",
        ok(
            "put",
            db.put_media_upload_part(later, part(3, "e3", 5)).await,
        )?,
    )?;
    eq!(
        "delete: stored bytes",
        ok("delete", db.delete_media_upload(later).await)?,
        Some(5)
    )?;
    eq!(
        "delete again",
        ok("delete", db.delete_media_upload(later).await)?,
        None
    )?;
    eq!(
        "parts gone",
        ok("parts", db.media_upload_parts(later).await)?,
        vec![]
    )?;

    let last = ok("create", db.create_media_upload(upload(v, "k5", T0)).await)?;
    that(
        "part 1",
        ok(
            "put",
            db.put_media_upload_part(last, part(1, "e1", 10)).await,
        )?,
    )?;
    ok("delete_user", db.delete_user(&ADMIN, v, T0).await)?;
    eq!(
        "the user's upload goes with it",
        ok("get", db.media_upload(last).await)?,
        None
    )?;
    eq!(
        "and its parts",
        ok("parts", db.media_upload_parts(last).await)?,
        vec![]
    )?;
    Ok(())
}
