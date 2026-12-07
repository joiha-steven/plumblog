//! Uploads in parts: a file over the single upload's cap goes to an R2 multipart upload one
//! part at a time, each streamed from the request to R2 unread (decision
//! 2026-12-07-chunked-upload). Only the uploader sees or touches its upload: anyone else gets
//! 404, as for an id that does not exist. The rows (`media_uploads`, `media_upload_parts`) are
//! what lets a client resume after a lost connection and the cron clean up what was left.

use std::fmt::Arguments;

use plumblog_auth::{Crypto, base64url};
use plumblog_model::api::{RouteId, UPLOAD_PART_BYTES, UPLOAD_PARTS_TTL_MS};
use plumblog_model::image_strip::Mode;
use plumblog_model::media_types::{self, Kind, OCTET_STREAM, SNIFF_HEAD, SNIFF_TAIL};
use plumblog_model::{Error, ErrorCode, Permission, Result, UserId};
use plumblog_store::{
    Media, MediaStore, MediaUpload, MediaUploadStore, NewMedia, NewMediaUpload, UploadPart,
};
use plumblog_syslog::Scope;
use worker::{Bucket, Data, HttpMetadata, MultipartUpload, Range, UploadedPart};

use super::media::{
    alt, bucket, existing, file_max, invalid, key_name, media_json, release, reserve, stored_name,
    strip_mode, type_refused,
};
use super::{Input, Principal, changed};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};
use crate::d1::D1Store;

/// The part size as an `i64`, the type of every size in the rows.
fn part_bytes() -> i64 {
    i64::try_from(UPLOAD_PART_BYTES).unwrap_or(i64::MAX)
}

/// Bytes part `n` must have: [`UPLOAD_PART_BYTES`] but the last, which has the rest.
fn part_size(u: &MediaUpload, n: i64) -> i64 {
    if n < u.parts {
        u.part_bytes
    } else {
        u.bytes - u.part_bytes * (u.parts - 1)
    }
}

fn upload_json(u: &MediaUpload, parts: &[UploadPart]) -> String {
    let media = u.media_id.map(|m| m.0);
    upload_view(
        u.id,
        [u.bytes, u.part_bytes, u.parts, u.created_at],
        media,
        parts,
    )
}

/// The upload's answer from its id and `[bytes, part_bytes, parts, created_at]`.
fn upload_view(
    id: i64,
    [bytes, part_bytes, parts, created_at]: [i64; 4],
    media: Option<i64>,
    done: &[UploadPart],
) -> String {
    let done: Vec<String> = done.iter().map(|p| p.n.to_string()).collect();
    object(&[
        ("id", Out::Int(id)),
        ("bytes", Out::Int(bytes)),
        ("part_bytes", Out::Int(part_bytes)),
        ("parts", Out::Int(parts)),
        ("done", Out::Raw(format!("[{}]", done.join(",")))),
        ("media", media.map_or(Out::Null, Out::Int)),
        (
            "expires_at",
            Out::Int(created_at.saturating_add(UPLOAD_PARTS_TTL_MS)),
        ),
    ])
}

// One log line each, in one place: the call sites only build their arguments.
fn info(rid: &str, id: i64, what: Arguments<'_>) {
    worker::console_log!("[{rid}] media upload {id}: {what}");
}

fn warn(rid: &str, id: i64, what: Arguments<'_>) {
    worker::console_warn!("[{rid}] media upload {id}: {what}");
}

fn fail(rid: &str, id: i64, what: Arguments<'_>) {
    worker::console_error!("[{rid}] media upload {id}: {what}");
}

/// Deletes `u`'s object; whether it went (a failure is logged).
async fn delete_object(r2: &Bucket, rid: &str, u: &MediaUpload) -> bool {
    let Err(e) = r2.delete(u.r2_key.clone()).await else {
        return true;
    };
    fail(
        rid,
        u.id,
        format_args!("R2 object {} is left behind: {e}", u.r2_key),
    );
    false
}

/// An R2 failure as the storage error; the dispatcher logs it with the request id.
fn storage(what: &str, key: &str, e: &worker::Error) -> Error {
    Error::new(
        ErrorCode::Storage,
        format!("media upload in parts: {what} {key}: {e}"),
    )
}

/// The R2 handle of `u`'s multipart upload.
fn resume(r2: &Bucket, u: &MediaUpload) -> worker::Result<MultipartUpload> {
    r2.resume_multipart_upload(u.r2_key.clone(), u.r2_upload_id.clone())
}

/// The caller's upload `id`; `NotFound` for one that does not exist or is another user's, alike
/// (the answer; only the log line, which carries the detail, tells them apart).
async fn own(ctx: &Ctx, user: UserId, id: i64) -> Result<MediaUpload> {
    match ctx.store.media_upload(id).await? {
        Some(u) if u.user == user => Ok(u),
        found => Err(Error::new(
            ErrorCode::NotFound,
            if found.is_some() {
                "media upload is another user's"
            } else {
                "media upload not found"
            },
        )),
    }
}

/// The declared type and size of a new upload in parts, checked, with the text fields.
async fn start_checks<'a>(
    ctx: &Ctx,
    input: &'a Input,
) -> Result<(&'static media_types::MediaType, &'a str, i64, String)> {
    let mime = input.str("mime").unwrap_or_default();
    let Some(ty) = media_types::find(mime) else {
        return Err(type_refused("mime", "not an accepted type"));
    };
    if mime == OCTET_STREAM {
        return Err(type_refused("mime", "send the file's own type"));
    }
    alt(input.str("alt").unwrap_or_default())?;
    let name = key_name(input.str("name").unwrap_or_default())?;
    let bytes = input.int("bytes").unwrap_or(0);
    // Nothing over the single upload's cap can be scrubbed, so nothing goes in parts while
    // anonymity mode is on.
    if strip_mode(ctx).await? == Mode::All {
        return Err(Error::new(
            ErrorCode::MediaAnonymityFiles,
            "anonymity mode is on: a file this large cannot be cleaned",
        )
        .at("mime"));
    }
    if let Some(cap) = ty.cap.and_then(|c| i64::try_from(c).ok())
        && bytes > cap
    {
        return Err(
            Error::new(ErrorCode::BodyTooLarge, "bytes: over this type's cap")
                .at("bytes")
                .with_number("limit_bytes", cap),
        );
    }
    let single = i64::try_from(ctx.plan().await.limits().media_body_max).unwrap_or(i64::MAX);
    if bytes <= single {
        return Err(invalid(
            "bytes",
            &format!(
                "media upload in parts: {bytes} bytes fit one request (up to {single}): use POST /api/v1/media"
            ),
        ));
    }
    let max = file_max(ctx).await?;
    if bytes > max {
        return Err(
            Error::new(ErrorCode::BodyTooLarge, "bytes: over the largest file")
                .at("bytes")
                .with_number("limit_bytes", max),
        );
    }
    Ok((ty, mime, bytes, name))
}

/// Whether a picture may go up in parts: location is always removed from pictures (the owner's
/// rule), and the Worker cannot read a file this large, so only the admin in a signed-in browser
/// may send one, having removed location before splitting it, and it must say so. The trust
/// model of `media::upload_scrubbed`: the client's word, which a lying client spends only on its
/// own uploader's metadata. A token (CLI, MCP, scripts) is 403: such a picture must be made
/// smaller than 20 MiB, which the single upload scrubs itself.
fn picture_scrubbed(p: &Principal, input: &Input) -> Result<bool> {
    if !matches!(p, Principal::Session { .. }) {
        return Err(Error::new(
            ErrorCode::Forbidden,
            "mime: a picture over the single upload's cap can only be uploaded from the admin, which removes its location first",
        )
        .at("mime"));
    }
    if input.bool("scrubbed") != Some(true) {
        return Err(invalid(
            "scrubbed",
            "a picture this large must have its location removed first (a request without scrubbed=true)",
        ));
    }
    Ok(true)
}

/// Whether `u` is past its time: the cron would abort it, so nothing more is taken for it.
fn expired(ctx: &Ctx, u: &MediaUpload) -> bool {
    ctx.now >= u.created_at.saturating_add(UPLOAD_PARTS_TTL_MS)
}

/// Refuses an unfinished upload past its time (404, as the cron will make it), or once
/// anonymity mode is on: nothing over the single upload's cap can be cleaned, so the upload is
/// aborted then, as `DELETE` would (409 `media.anonymity_files`).
async fn still_open(ctx: &Ctx, u: &MediaUpload) -> Result<()> {
    if expired(ctx, u) {
        return Err(Error::new(
            ErrorCode::NotFound,
            "media upload is past its 24 hours",
        ));
    }
    if strip_mode(ctx).await? == Mode::All {
        drop_upload(&ctx.store, &bucket(ctx)?, ctx.request_id.as_str(), u).await;
        return Err(Error::new(
            ErrorCode::MediaAnonymityFiles,
            "anonymity mode is on: a file this large cannot be cleaned; the upload was aborted",
        ));
    }
    Ok(())
}

/// `POST /api/v1/media/uploads`: checks the file's declared type and size, reserves its bytes
/// against today's cap, then creates the R2 multipart upload and its row (aborting the first and
/// giving the bytes back when the row fails).
pub async fn start(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.require(Permission::UploadMedia)?;
    let rid = ctx.request_id.as_str();
    let (ty, mime, bytes, name) = start_checks(ctx, input).await?;
    let scrubbed = ty.kind == Kind::Picture && picture_scrubbed(p, input)?;
    let alt_text = input.str("alt").unwrap_or_default();
    // A picture this large gets no sizes: stored as a plain file (served as a download), under
    // its own extension.
    let stored_mime = if ty.kind == Kind::Picture {
        OCTET_STREAM
    } else {
        mime
    };
    let name = stored_name(ctx, Mode::Location, &name, mime)?;
    // 128 random bits: R2 keys are never listed publicly, but must not be guessable from ids.
    let mut random = [0u8; 16];
    ctx.crypto.random_bytes(&mut random)?;
    let key = format!("media/{}/{name}", base64url::encode(&random));
    let r2 = bucket(ctx)?;
    let day = reserve(ctx, p, bytes).await?;
    let mp = match r2
        .create_multipart_upload(key.clone())
        .http_metadata(HttpMetadata {
            content_type: Some(stored_mime.to_owned()),
            ..HttpMetadata::default()
        })
        .execute()
        .await
    {
        Ok(mp) => mp,
        Err(e) => {
            release(&ctx.store, rid, day, bytes).await;
            return Err(storage("create", &key, &e));
        }
    };
    let pb = part_bytes();
    let parts = bytes.div_euclid(pb) + i64::from(bytes % pb != 0);
    let new = NewMediaUpload {
        user: user.id,
        r2_key: key.clone(),
        r2_upload_id: mp.upload_id().await,
        mime: mime.to_owned(),
        stored_mime: stored_mime.to_owned(),
        name,
        alt: alt_text.to_owned(),
        bytes,
        part_bytes: pb,
        parts,
        day,
        created_at: ctx.now,
        scrubbed,
    };
    let id = match ctx.store.create_media_upload(new).await {
        Ok(id) => id,
        Err(e) => {
            if let Err(ae) = mp.abort().await {
                worker::console_error!("[{rid}] media upload {key}: row failed, abort too: {ae}");
            }
            release(&ctx.store, rid, day, bytes).await;
            return Err(e);
        }
    };
    info(
        rid,
        id,
        format_args!("started: {bytes} bytes of {mime} in {parts} parts, stored as {stored_mime}"),
    );
    let view = [bytes, pb, parts, ctx.now];
    Ok(Reply::json(201, upload_view(id, view, None, &[])))
}

/// The upload routes with a JSON body or none.
pub async fn route(ctx: &Ctx, p: &Principal, id: RouteId, input: &Input) -> Result<Reply> {
    match id {
        RouteId::MediaUploadStart => start(ctx, p, input).await,
        RouteId::MediaUploadGet => get(ctx, p, input).await,
        RouteId::MediaUploadComplete => complete(ctx, p, input).await,
        RouteId::MediaUploadAbort => abort(ctx, p, input).await,
        // A part's body is streamed (`v1::dispatch_part`); a buffered one never gets here. Only
        // the part route can reach this arm (v1's dispatch), so the text names it: formatting the
        // id would link RouteId's Debug, every route's name, into the Worker for one log line.
        _ => Err(Error::new(
            ErrorCode::Internal,
            "media upload part: a buffered body reached the JSON upload route",
        )),
    }
}

/// `GET /api/v1/media/uploads/{id}`: which parts are stored, to resume from.
pub async fn get(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.require(Permission::UploadMedia)?;
    let u = own(ctx, user.id, input.id()).await?;
    let parts = ctx.store.media_upload_parts(u.id).await?;
    Ok(Reply::json(200, upload_json(&u, &parts)))
}

/// `PUT /api/v1/media/uploads/{id}/parts/{n}`: the request body, of declared length `len`, goes
/// to R2 as a stream once the upload, the part number and the length check out; a refusal
/// never reads it. Sending a part again costs no daily bytes (the whole file was reserved at the
/// start); what bounds repeats is the caller's write counter (`v1::write_limit`).
pub async fn part(
    ctx: &Ctx,
    p: &Principal,
    input: &Input,
    stream: worker::web_sys::ReadableStream,
    len: usize,
) -> Result<Reply> {
    let user = p.require(Permission::UploadMedia)?;
    let u = own(ctx, user.id, input.id()).await?;
    let n = input.int("n").unwrap_or(0);
    if u.media_id.is_some() {
        return Err(Error::new(
            ErrorCode::Conflict,
            "media upload is completed already",
        ));
    }
    still_open(ctx, &u).await?;
    if !(1..=u.parts).contains(&n) {
        return Err(invalid("n", "outside the upload's parts"));
    }
    let want = part_size(&u, n);
    let len = i64::try_from(len).unwrap_or(i64::MAX);
    if len != want {
        return Err(invalid(
            "body",
            &format!(
                "media upload {}: part {n} is {len} bytes, must be {want}",
                u.id
            ),
        ));
    }
    let number = u16::try_from(n).map_err(|_| invalid("n", "too large"))?;
    let mp = resume(&bucket(ctx)?, &u).map_err(|e| storage("resume", &u.r2_key, &e))?;
    let stored = mp
        .upload_part(number, Data::ReadableStream(stream))
        .await
        .map_err(|e| storage("part", &u.r2_key, &e))?;
    let written = ctx
        .store
        .put_media_upload_part(
            u.id,
            UploadPart {
                n,
                etag: stored.etag(),
                bytes: len,
            },
        )
        .await?;
    if !written {
        return Err(Error::new(
            ErrorCode::Conflict,
            "media upload was completed or aborted meanwhile",
        ));
    }
    let parts = ctx.store.media_upload_parts(u.id).await?;
    Ok(Reply::json(200, upload_json(&u, &parts)))
}

/// The part numbers of `1..=parts` not in `done` (ascending), as [first, last] ranges.
fn missing(parts: i64, done: &[UploadPart]) -> Vec<[i64; 2]> {
    let mut out: Vec<[i64; 2]> = Vec::new();
    let mut have = done.iter().map(|p| p.n).peekable();
    for n in 1..=parts {
        while have.next_if(|h| *h < n).is_some() {}
        if have.next_if_eq(&n).is_some() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last[1] + 1 == n => last[1] = n,
            _ => out.push([n, n]),
        }
    }
    out
}

/// The bytes of `key` in `range`.
async fn read_range(r2: &Bucket, key: &str, range: Range) -> Result<Vec<u8>> {
    let obj = r2
        .get(key.to_owned())
        .range(range)
        .execute()
        .await
        .map_err(|e| storage("get", key, &e))?;
    let Some(body) = obj.as_ref().and_then(worker::Object::body) else {
        return Err(Error::new(
            ErrorCode::Storage,
            format!("media upload in parts: R2 object {key} is missing or has no body"),
        ));
    };
    body.bytes().await.map_err(|e| storage("read", key, &e))
}

/// The completed object's type from its edges ([`media_types::sniff_edges`]): the first 64 KiB,
/// and the last for a ZIP (Office files are told apart there).
async fn sniffed(r2: &Bucket, u: &MediaUpload) -> Result<Option<&'static str>> {
    let total = u64::try_from(u.bytes).unwrap_or(0);
    let head_len = total.min(SNIFF_HEAD as u64);
    let offset = 0;
    let head = read_range(
        r2,
        &u.r2_key,
        Range::OffsetWithLength {
            offset,
            length: head_len,
        },
    )
    .await?;
    let tail = if head.starts_with(b"PK") {
        let suffix = total.min(SNIFF_TAIL as u64);
        read_range(r2, &u.r2_key, Range::Suffix { suffix }).await?
    } else {
        Vec::new()
    };
    Ok(media_types::sniff_edges(&head, &tail, total))
}

/// Deletes a completed object whose bytes are refused, and the upload with it. The bytes stay
/// counted against the day: they were stored (`release` gives back only what never was).
async fn discard(ctx: &Ctx, r2: &Bucket, u: &MediaUpload) {
    let rid = ctx.request_id.as_str();
    delete_object(r2, rid, u).await;
    if let Err(e) = ctx.store.delete_media_upload(u.id).await {
        fail(rid, u.id, format_args!("row delete failed: {e}"));
    }
}

/// Merges the stored parts into the object; its size. An object an earlier call merged (whose
/// answer was lost) is taken as it is. When R2 refuses the merge and there is no object, the
/// binding does not say which part was bad (two sends of one part at the same moment can leave D1
/// the losing etag): the answer is 409 with every part `missing`, and each part sent again
/// replaces its row. Rare, and it costs one re-send of the file; never a stuck upload. The rows
/// are not dropped (a D1 write here costs ~300 B of the Worker's size budget).
async fn merge(r2: &Bucket, rid: &str, u: &MediaUpload, parts: &[UploadPart]) -> Result<u64> {
    let list: Vec<UploadedPart> = parts
        .iter()
        .filter_map(|p| Some(UploadedPart::new(u16::try_from(p.n).ok()?, p.etag.clone())))
        .collect();
    let mp = resume(r2, u).map_err(|e| storage("resume", &u.r2_key, &e))?;
    Ok(match mp.complete(list).await {
        Ok(obj) => obj.size(),
        // Completed by an earlier call whose answer was lost: the object is there.
        Err(e) => match r2.head(u.r2_key.clone()).await {
            Ok(Some(obj)) => {
                info(
                    rid,
                    u.id,
                    format_args!("R2 complete refused ({e}); the object exists"),
                );
                obj.size()
            }
            Ok(None) => {
                warn(
                    rid,
                    u.id,
                    format_args!("R2 complete refused ({e}); all parts to send again"),
                );
                return Err(parts_missing(vec![[1, u.parts]]));
            }
            Err(_) => return Err(storage("complete", &u.r2_key, &e)),
        },
    })
}

/// 409 with the part ranges to send (again).
fn parts_missing(gaps: Vec<[i64; 2]>) -> Error {
    Error::new(ErrorCode::Conflict, "media upload: parts are missing").with_pairs("missing", gaps)
}

/// `POST /api/v1/media/uploads/{id}/complete`: merges the parts in R2, checks the object's size
/// and type, then writes the item. Safe to call again at any point: a merged object is found by
/// its key, and an item already written is answered with 200.
pub async fn complete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.require(Permission::UploadMedia)?;
    let rid = ctx.request_id.as_str();
    let u = own(ctx, user.id, input.id()).await?;
    if let Some(id) = u.media_id {
        return existing(ctx, &ctx.store.get_media(id).await?).await;
    }
    still_open(ctx, &u).await?;
    let parts = ctx.store.media_upload_parts(u.id).await?;
    let gaps = missing(u.parts, &parts);
    if !gaps.is_empty() {
        return Err(parts_missing(gaps));
    }
    let r2 = bucket(ctx)?;
    let size = merge(&r2, rid, &u, &parts).await?;
    if u64::try_from(u.bytes).ok() != Some(size) {
        discard(ctx, &r2, &u).await;
        return Err(Error::new(
            ErrorCode::Storage,
            format!(
                "media upload {}: R2 object is {size} bytes, upload said {}",
                u.id, u.bytes
            ),
        ));
    }
    let found = sniffed(&r2, &u).await?;
    if !found.is_some_and(|f| media_types::matches(f, &u.mime)) {
        discard(ctx, &r2, &u).await;
        let why = format!(
            "media upload {}: declared {}, the bytes are {found:?}",
            u.id, u.mime
        );
        return Err(type_refused("mime", &why));
    }
    let new = NewMedia {
        r2_key: u.r2_key.clone(),
        mime: u.stored_mime.clone(),
        bytes: u.bytes,
        width: 1,
        height: 1,
        alt: u.alt.clone(),
        variants_json: "[]".to_owned(),
        uploaded_by: Some(user.id),
        created_at: ctx.now,
        // Never hashed: the Worker cannot read 500 MiB within its CPU budget, and a row never
        // carries a hash its bytes were not checked against.
        sha256: None,
        stripped: false,
    };
    let (id, fresh) = match ctx.store.create_media(new.clone()).await {
        Ok(id) => (id, true),
        // Another call wrote the item first, or this one's mark failed after writing it.
        Err(e) if e.code == ErrorCode::Conflict => {
            match ctx.store.media_id_by_key(&u.r2_key).await? {
                Some(id) => (id, false),
                None => return Err(e),
            }
        }
        Err(e) => return Err(e),
    };
    // A failed mark after this call's item write undoes the item: left unmarked, a DELETE that
    // looked the key up before the item existed would delete the object under it.
    let marked = match ctx.store.complete_media_upload(u.id, id).await {
        Ok(false) if fresh => match ctx.store.media_upload(u.id).await {
            Ok(None) => Err(Error::new(
                ErrorCode::NotFound,
                format!("media upload {} was aborted", u.id),
            )),
            r => r.map(drop),
        },
        r => r.map(drop),
    };
    match marked {
        Err(e) if !fresh => return Err(e),
        // The mark may have landed though its answer was lost: then the upload is completed.
        Err(e) if !is_marked(ctx, u.id, id).await => {
            return Err(undo_item(ctx, &r2, &u, id, e).await);
        }
        _ => {}
    }
    if !fresh {
        return existing(ctx, &ctx.store.get_media(id).await?).await;
    }
    changed(ctx, p, "media.upload", &id.0.to_string()).await;
    info(rid, u.id, format_args!("completed as media {}", id.0));
    let m = Media {
        id,
        r2_key: new.r2_key,
        mime: new.mime,
        bytes: new.bytes,
        width: 1,
        height: 1,
        alt: new.alt,
        variants_json: new.variants_json,
        uploaded_by: new.uploaded_by,
        created_at: new.created_at,
        sha256: None,
        stripped: false,
    };
    Ok(Reply::json(201, media_json(ctx, &m, Some(&[]))))
}

/// Whether upload `upload` is marked completed as `id`.
async fn is_marked(ctx: &Ctx, upload: i64, id: plumblog_model::MediaId) -> bool {
    matches!(ctx.store.media_upload(upload).await, Ok(Some(u)) if u.media_id == Some(id))
}

/// Takes back the item of a completion whose mark failed, or whose upload was aborted (by its
/// uploader or the cron) while it merged. An aborted upload's object goes too. An upload still
/// open keeps it: R2 cannot merge those parts a second time, so without the object the upload
/// could never finish, and with it the next complete writes the item again. The upload's row is
/// read after the item is gone, so an abort at the same moment either is seen here or finds no
/// item and deletes the object itself. Returns `e`: 404 for an aborted upload, as for any upload
/// that is gone, or the mark's own error.
async fn undo_item(
    ctx: &Ctx,
    r2: &Bucket,
    u: &MediaUpload,
    id: plumblog_model::MediaId,
    e: Error,
) -> Error {
    let rid = ctx.request_id.as_str();
    warn(
        rid,
        u.id,
        format_args!("completion undone ({e}): media {} removed", id.0),
    );
    if let Err(d) = ctx.store.delete_media(id).await {
        // The row stays (and so must its bytes): the next complete finds it by its key.
        fail(rid, u.id, format_args!("media {} kept: {d}", id.0));
        return e;
    }
    let aborted = e.code == ErrorCode::NotFound
        || match ctx.store.media_upload(u.id).await {
            Ok(row) => row.is_none(),
            // Unknown: kept. The upload's row, if there, still names it for a retry or the cron.
            Err(d) => {
                fail(rid, u.id, format_args!("{} kept: {d}", u.r2_key));
                false
            }
        };
    if aborted {
        delete_object(r2, rid, u).await;
    }
    e
}

/// Aborts `u` in R2 and deletes its rows, giving back the reserved bytes of parts never stored;
/// a completed upload loses only its row (the item stays). Then an object merged under its key
/// that no item names is deleted: R2 refuses the abort of a merged upload (local R2 accepts it
/// silently), and a completion that merged and then failed before its item (D1's daily cap, a
/// failed read) would otherwise leave it forever, outside the library and backups (R2's 7-day
/// rule covers only unmerged uploads). The row goes before the key is looked at, which makes this
/// safe against a completion running at the same moment, in every order:
/// - it merges after the abort: R2 refuses the merge, nothing is stored;
/// - it writes its item before the lookup: the object is kept, and its mark then finds the row
///   gone and `undo_item` removes both (or the mark came first: completed, both stay; or the
///   mark itself fails: `undo_item` sees the row gone and removes both);
/// - it writes its item after the lookup: the row is gone, so its mark fails and `undo_item`
///   removes the item (and the object, if this has not);
/// - it reads the object after the delete: it fails before writing an item.
///
/// A row delete that fails keeps the object too (the row is still there for a retry or the cron).
/// Returns the R2 and D1 calls made, for the cron.
async fn drop_upload(store: &D1Store, r2: &Bucket, rid: &str, u: &MediaUpload) -> u32 {
    let open = u.media_id.is_none();
    let mut calls = 1;
    if open {
        calls += 1;
        crate::subrequests::count();
        let aborted = match resume(r2, u) {
            Ok(mp) => mp.abort().await,
            Err(e) => Err(e),
        };
        if let Err(e) = aborted {
            warn(rid, u.id, format_args!("R2 abort refused ({e})"));
        }
    }
    match store.delete_media_upload(u.id).await {
        Ok(stored) if open => {
            if let Some(stored) = stored {
                calls += 1;
                release(store, rid, u.day, (u.bytes - stored).max(0)).await;
            }
            calls += sweep_orphan(store, r2, rid, u).await;
        }
        Ok(_) => {}
        Err(e) => fail(rid, u.id, format_args!("row delete failed: {e}")),
    }
    calls
}

/// The last step of [`drop_upload`]: deletes the object under `u`'s key when no item names it.
/// Returns the calls made (item lookup, head, delete).
async fn sweep_orphan(store: &D1Store, r2: &Bucket, rid: &str, u: &MediaUpload) -> u32 {
    match store.media_id_by_key(&u.r2_key).await {
        Ok(None) => {}
        Ok(Some(id)) => {
            let kept = format_args!("object {} is media {}'s, kept", u.r2_key, id.0);
            info(rid, u.id, kept);
            return 1;
        }
        Err(e) => {
            fail(rid, u.id, format_args!("item lookup: {e}"));
            return 1;
        }
    }
    crate::subrequests::count();
    match r2.head(u.r2_key.clone()).await {
        Ok(Some(_)) => {}
        Ok(None) => return 2,
        Err(e) => {
            fail(rid, u.id, format_args!("R2 head {}: {e}", u.r2_key));
            return 2;
        }
    }
    crate::subrequests::count();
    if delete_object(r2, rid, u).await {
        let had = format_args!("merged object {} had no item; deleted", u.r2_key);
        warn(rid, u.id, had);
    }
    3
}

/// `DELETE /api/v1/media/uploads/{id}`.
pub async fn abort(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.require(Permission::UploadMedia)?;
    let u = own(ctx, user.id, input.id()).await?;
    let rid = ctx.request_id.as_str();
    drop_upload(&ctx.store, &bucket(ctx)?, rid, &u).await;
    info(rid, u.id, format_args!("aborted by its uploader"));
    Ok(Reply::empty())
}

/// The cron job's name in its log lines.
pub const UPLOADS_JOB: &str = "media.uploads";
/// Most calls one upload's cleanup makes ([`drop_upload`]): abort, row batch, release, item
/// lookup, head, delete.
const PER_UPLOAD: u32 = 6;
/// The cron takes an upload this long after it started: its TTL plus an hour, so a completion
/// that began just before the TTL has long finished (or failed) before the cron looks at its key.
const SWEEP_AFTER_MS: i64 = UPLOAD_PARTS_TTL_MS + 60 * 60 * 1000;
/// Most uploads one run cleans: the rest wait for the next run.
const MAX_PER_RUN: u32 = 8;

/// The cron's cleanup: uploads created more than [`SWEEP_AFTER_MS`] ago, oldest first, as many
/// as `budget` subrequests allow: an unfinished one is aborted (its R2 parts removed, the bytes of
/// parts never stored given back, a merged object no item names deleted), a completed one loses
/// its row. Returns the calls made.
pub async fn cleanup(
    env: &worker::Env,
    store: &D1Store,
    scope: &Scope,
    now: i64,
    budget: u32,
) -> u32 {
    let prefix = scope.log_prefix();
    let rid = prefix.as_str();
    let room = budget.saturating_sub(1) / PER_UPLOAD;
    let limit = room.min(MAX_PER_RUN);
    if limit == 0 {
        return 0;
    }
    let old = match store.stale_media_uploads(now - SWEEP_AFTER_MS, limit).await {
        Ok(old) => old,
        Err(e) => {
            worker::console_error!("{rid} job.run {UPLOADS_JOB}: {e}");
            return 1;
        }
    };
    let mut used = 1;
    if old.is_empty() {
        return used;
    }
    let r2 = match env.bucket("MEDIA") {
        Ok(r2) => r2,
        Err(e) => {
            worker::console_error!("{rid} job.run {UPLOADS_JOB}: no R2 binding MEDIA: {e}");
            return used;
        }
    };
    let (mut aborted, mut done) = (0, 0);
    for u in &old {
        used += drop_upload(store, &r2, rid, u).await;
        if u.media_id.is_none() {
            aborted += 1;
        } else {
            done += 1;
        }
    }
    worker::console_log!("{rid} job.run {UPLOADS_JOB} aborted={aborted} completed_removed={done}");
    used
}
