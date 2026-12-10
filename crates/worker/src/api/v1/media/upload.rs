//! The upload path: scrub, checksum, R2 put, then the row.

use plumblog_auth::{Crypto, base64url};
use plumblog_model::api::ANONYMITY_SETTING;
use plumblog_model::image_strip::Mode;
use plumblog_model::media_types::{self, Kind};
use plumblog_model::{Error, ErrorCode, MediaId, Permission, Result, UserId, image};
use plumblog_store::{Media, MediaStore, NewMedia, SettingsStore, anonymity};
use worker::HttpMetadata;
use worker::js_sys::Reflect;
use worker::wasm_bindgen::JsValue;

use super::super::{Input, Principal, changed};
use super::{MAX_SIDE, alt, bucket, invalid, key_name, media_json, release, reserve, type_refused};
use crate::api::{Ctx, Reply};

/// The `sha256` query field: 64 lowercase hex characters, as text and as the 32 bytes R2
/// checks the body against.
pub(in crate::api::v1) fn sha256_field(text: &str) -> Result<(String, Vec<u8>)> {
    let bad = || invalid("sha256", "64 lowercase hex characters");
    if text.len() != 64 {
        return Err(bad());
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let bytes = text
        .as_bytes()
        .chunks(2)
        .map(|p| Some(digit(p[0])? << 4 | digit(p[1])?))
        .collect::<Option<Vec<u8>>>()
        .ok_or_else(bad)?;
    Ok((text.to_owned(), bytes))
}

/// R2's error code for a body that is not the checksum the put named (`BadDigest`).
pub(super) const R2_BAD_DIGEST: f64 = 10_037.0;

/// R2 refused the put because the body is not the `sha256` the client named. Two signals,
/// because the runtimes differ: R2's numeric error `code` 10037 is the stable one where the
/// error carries it (`worker` keeps `code` only as a string, so it is read from the original
/// value); local workerd throws a plain `Error` with no `code` (checked in worker-test) whose
/// message says "The SHA-256 checksum you specified did not match what we received".
pub(super) fn checksum_mismatch(e: &worker::Error) -> bool {
    if let worker::Error::UnknownJsError { original, .. } = e
        && Reflect::get(original, &JsValue::from_str("code"))
            .ok()
            .and_then(|c| c.as_f64())
            == Some(R2_BAD_DIGEST)
    {
        return true;
    }
    let msg = e.to_string().to_ascii_lowercase();
    msg.contains("checksum") || msg.contains("baddigest")
}

/// What inserting an upload's row came to.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Inserted {
    New(MediaId),
    /// An identical upload by the same caller got its row in first.
    Winner(Media),
}

/// Inserts the upload's row. On any failure `remove_object` deletes this request's R2 object,
/// so no bytes stay without a row; when the failure is a `Conflict` on `sha256` (an identical
/// upload by the same caller won the race), the winner is returned instead of the error.
pub(super) async fn insert_row<S: MediaStore, F: Future<Output = ()>>(
    store: &S,
    new: &NewMedia,
    remove_object: impl FnOnce() -> F,
) -> Result<Inserted> {
    let e = match store.create_media(new.clone()).await {
        Ok(id) => return Ok(Inserted::New(id)),
        Err(e) => e,
    };
    remove_object().await;
    if e.code == ErrorCode::Conflict
        && e.field.as_deref() == Some("sha256")
        && let (Some(uploader), Some(hex)) = (new.uploaded_by, new.sha256.as_deref())
        && let Some(winner) = store
            .find_media_by_sha256(uploader, hex, new.stripped)
            .await?
    {
        return Ok(Inserted::Winner(winner));
    }
    Err(e)
}

/// The item answered when the caller already uploaded these bytes: 200, nothing written.
pub(in crate::api::v1) async fn existing(ctx: &Ctx, m: &Media) -> Result<Reply> {
    let usage = ctx.store.media_usage(m.id).await?;
    Ok(Reply::json(200, media_json(ctx, m, Some(&usage))))
}

/// The body with location metadata removed (docs/ARCHITECTURE.md, Privacy), as stored, with its
/// `sha256` and whether it changed. Unchanged: the body and the client's hash as they came (R2
/// checks the hash on the put). Changed: the client's hash was of other bytes, so it is not
/// used again: the hash is that of the bytes that are stored (one SHA-256 pass, the only one;
/// hashing the original too would double the CPU of a large photo, see Budgets), so a row and
/// a variant key never carry a hash their object does not have, and a retry of the same photo
/// is found by it. An image that cannot be proven free of location is refused, and the log
/// says why (format and reason, never content).
///
/// While anonymity mode is on, every metadata block goes, not only location
/// ([`strip_mode`]).
pub(super) async fn clean(
    ctx: &Ctx,
    mode: Mode,
    mime: &str,
    body: Vec<u8>,
    sha256: Option<(String, Vec<u8>)>,
) -> Result<(Vec<u8>, Option<(String, Vec<u8>)>, bool)> {
    let stripped = match plumblog_model::image_strip::strip_with(mime, &body, mode) {
        Ok(s) => s,
        Err(plumblog_model::image_strip::Unreadable(why)) => {
            worker::console_warn!(
                "[{}] upload refused ({mime}): {why}",
                ctx.request_id.as_str()
            );
            return Err(invalid("body", "the image metadata could not be read"));
        }
    };
    if let Some(note) = stripped.note {
        worker::console_warn!("[{}] upload ({mime}): {note}", ctx.request_id.as_str());
    }
    let Some(cleaned) = stripped.bytes else {
        return Ok((body, sha256, false));
    };
    if sha256.is_none() {
        return Ok((cleaned, None, true));
    }
    let sum = ctx.crypto.sha256(&cleaned).await?;
    Ok((cleaned, Some((base64url::hex(&sum), sum.to_vec())), true))
}

/// What an upload loses: location, or with anonymity mode on every metadata block
/// (docs/decisions/2026-12-05-anonymity-mode.md). One settings read per upload.
pub(crate) async fn strip_mode(ctx: &Ctx) -> Result<Mode> {
    let on = ctx.store.get_setting(ANONYMITY_SETTING).await?;
    Ok(if anonymity::is_on(on.as_deref()) {
        Mode::All
    } else {
        Mode::Location
    })
}

/// The file name an upload is stored under: as sent, or with anonymity mode on random, so
/// neither the R2 key nor the public URL keeps the name the file had on the owner's device.
pub(in crate::api::v1) fn stored_name(
    ctx: &Ctx,
    mode: Mode,
    name: &str,
    mime: &str,
) -> Result<String> {
    if mode == Mode::Location {
        // The extension is always the sniffed type's own: `invoice.hta` with a text body, or a
        // JPEG named `evil.html`, would otherwise save from our domain as a runnable file.
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let stem = if stem.is_empty() { "file" } else { stem };
        return Ok(format!("{stem}.{}", ext_of(mime)));
    }
    Ok(format!("{}.{}", random_stem(ctx)?, ext_of(mime)))
}

/// 16 hex characters of 64 random bits: the stem of a name that tells nothing.
pub(in crate::api::v1) fn random_stem(ctx: &Ctx) -> Result<String> {
    let mut r = [0u8; 8];
    ctx.crypto.random_bytes(&mut r)?;
    Ok(base64url::hex(&r))
}

/// The file extension a random name gets for `mime`.
pub(in crate::api::v1) fn ext_of(mime: &str) -> &'static str {
    media_types::find(mime).map_or("img", |t| t.ext)
}

/// The caller's row with hash `sha256` that may answer the upload. While anonymity mode is on
/// only a row the server stripped may: one stored while it was off keeps its real name and
/// metadata. Such a row and its stripped copy may share the hash (bytes with nothing to strip);
/// the unique index includes `stripped`, so both are stored with it and a retry finds its own.
pub(super) async fn reusable_match(
    ctx: &Ctx,
    uploader: UserId,
    mode: Mode,
    sha256: Option<&(String, Vec<u8>)>,
) -> Result<Option<Media>> {
    let Some((hex, _)) = sha256 else {
        return Ok(None);
    };
    ctx.store
        .find_media_by_sha256(uploader, hex, mode == Mode::All)
        .await
}

/// The accepted type an upload declares and the pixel size it must send: pictures only, a file
/// or video row keeps the 1 x 1 its CHECKs need.
pub(super) fn upload_type(input: &Input) -> Result<(&'static media_types::MediaType, i64, i64)> {
    let mime = input.str("mime").unwrap_or_default();
    let Some(ty) = media_types::find(mime) else {
        return Err(type_refused("mime", "not an accepted type"));
    };
    let (width, height) = if ty.kind == Kind::Picture {
        (
            input.int("width").unwrap_or(0),
            input.int("height").unwrap_or(0),
        )
    } else {
        (1, 1)
    };
    for (field, v) in [("width", width), ("height", height)] {
        if !(1..=MAX_SIDE).contains(&v) {
            return Err(invalid(field, "1-65536"));
        }
    }
    Ok((ty, width, height))
}

/// The bytes are the declared type, within its cap and, for a picture, its declared size.
pub(super) fn vet_body(
    ty: &media_types::MediaType,
    mime: &str,
    body: &[u8],
    width: i64,
    height: i64,
) -> Result<()> {
    // The cap first: sniffing text reads the whole body.
    if let Some(cap) = ty.cap.filter(|cap| body.len() > *cap) {
        return Err(Error::new(
            ErrorCode::BodyTooLarge,
            format!("body: over this type's {cap} byte cap"),
        )
        .at("body"));
    }
    match media_types::sniff(body) {
        Some(found) if media_types::matches(found, mime) => {}
        Some(_) => return Err(type_refused("mime", "the bytes are not this type")),
        None => {
            let why = match media_types::refused(body) {
                Some(what) => format!("the bytes are {what}, which the library never stores"),
                None => "the bytes are not an accepted type".to_owned(),
            };
            return Err(type_refused("mime", &why));
        }
    }
    if ty.kind == Kind::Picture && !image::size_matches(mime, body, width, height) {
        return Err(invalid("width", "not the size in the image header"));
    }
    Ok(())
}

/// `POST /api/v1/media`: the body is the original image; `mime` must be what its magic bytes
/// say and `width` x `height` what its header declares.
///
/// With `sha256` (the client hashed the body: hashing 20 MiB in the Worker costs most of the
/// CPU budget, see Budgets), an upload whose (caller, sha256) exists answers that item with 200
/// and writes nothing, so a retry makes no second copy; R2 checks the hash on put, so a wrong
/// one stores nothing and is 400. Two identical uploads at once: the row's unique index picks
/// one, the other removes its object and answers the winner. With anonymity mode on only a row
/// the server stripped is answered (see the dedupe checks below).
pub async fn upload(ctx: &Ctx, p: &Principal, input: &Input, body: Vec<u8>) -> Result<Reply> {
    let user = p.require(Permission::UploadMedia)?;
    let f = upload_fields(input)?;
    vet_body(f.ty, f.mime, &body, f.width, f.height)?;
    let mode = strip_mode(ctx).await?;
    // A file the Worker cannot scrub may carry the owner's name or location (PDF, Office, video).
    if mode == Mode::All && !f.ty.anonymous_ok {
        return Err(Error::new(
            ErrorCode::MediaAnonymityFiles,
            "anonymity mode is on: this type can carry your name or location and cannot be cleaned",
        )
        .at("mime"));
    }
    // A file in anonymity mode is never matched to an older row and keeps no hash: the old row
    // may hold the real file name (stored while the mode was off), and answering it would put
    // that name in an anonymous post. R2 still checks the client's hash on the put.
    let picture = f.ty.kind == Kind::Picture;
    let dedupe = picture || mode != Mode::All;
    if dedupe && let Some(m) = reusable_match(ctx, user.id, mode, f.sha256.as_ref()).await? {
        return existing(ctx, &m).await;
    }
    // Only pictures are scrubbed; the other types allowed in this mode carry no metadata of
    // their own (text, archives stored as sent).
    let (body, sha256, scrubbed) = if picture {
        clean(ctx, mode, f.mime, body, f.sha256.clone()).await?
    } else {
        (body, f.sha256.clone(), false)
    };
    let name = stored_name(ctx, mode, &f.name, f.mime)?;
    // A scrubbed body has a hash of its own: a retry of the same photo is found by it.
    if scrubbed && let Some(m) = reusable_match(ctx, user.id, mode, sha256.as_ref()).await? {
        return existing(ctx, &m).await;
    }
    let bytes = i64::try_from(body.len()).unwrap_or(i64::MAX);
    store(
        ctx,
        p,
        user.id,
        &f,
        name,
        mode,
        (sha256, dedupe),
        Payload::Bytes(body),
        bytes,
    )
    .await
}

/// `POST /api/v1/media?scrubbed=true`: the browser already removed the location (the admin's
/// copy of `image_strip`, decision 2026-12-07-upload-stream), so the body goes to R2 as a
/// stream and the Worker never reads it: reading costs ~1.4 ms CPU per MB, over the free
/// plan's 10 ms for any photo above ~5 MB. The Worker can no longer see the bytes, so it
/// does not check them: the declared type and size are taken as sent, and R2 checks `sha256`.
/// A client that lies here leaks only its own uploader's metadata, which the owner accepted.
///
/// Only a picture type may be sent this way (the types the browser's scrub knows): any other
/// file is sniffed, capped and checked by the full path, so it never goes through unread.
/// Only a signed-in browser session may say it (never a token, MCP or `blog`, which keep the
/// full path), and never while anonymity mode is on, which needs the whole-file rebuild.
/// The stored name and its extension come from the declared type, as on the full path.
///
/// # Errors
/// `Forbidden` for a token, `Conflict` on `scrubbed` while anonymity is on (the client sends
/// the file again without the flag), `InvalidInput` on `scrubbed` for a type that is not a
/// picture, and on `sha256` when it is missing.
pub async fn upload_scrubbed(
    ctx: &Ctx,
    p: &Principal,
    input: &Input,
    stream: worker::web_sys::ReadableStream,
    len: usize,
) -> Result<Reply> {
    let user = p.require(Permission::UploadMedia)?;
    if !matches!(p, Principal::Session { .. }) {
        return Err(Error::new(
            ErrorCode::Forbidden,
            "scrubbed: only the admin in a browser may send a body it has scrubbed",
        )
        .at("scrubbed"));
    }
    let mode = strip_mode(ctx).await?;
    if mode == Mode::All {
        return Err(Error::new(
            ErrorCode::Conflict,
            "scrubbed: anonymity mode is on, so the server scrubs the whole file; send it without the flag",
        )
        .at("scrubbed"));
    }
    let f = upload_fields(input)?;
    if f.ty.kind != Kind::Picture {
        return Err(invalid("scrubbed", "only a picture can be sent scrubbed"));
    }
    if f.sha256.is_none() {
        return Err(invalid("sha256", "required with scrubbed"));
    }
    if let Some(m) = reusable_match(ctx, user.id, mode, f.sha256.as_ref()).await? {
        return existing(ctx, &m).await;
    }
    let name = stored_name(ctx, mode, &f.name, f.mime)?;
    worker::console_log!(
        "[{}] media upload: {} bytes streamed to R2, scrubbed in the browser",
        ctx.request_id.as_str(),
        len
    );
    let bytes = i64::try_from(len).unwrap_or(i64::MAX);
    let sha256 = f.sha256.clone();
    store(
        ctx,
        p,
        user.id,
        &f,
        name,
        mode,
        (sha256, true),
        Payload::Stream(stream),
        bytes,
    )
    .await
}

/// What an upload's query says, checked.
pub(super) struct UploadFields<'a> {
    mime: &'a str,
    ty: &'static media_types::MediaType,
    width: i64,
    height: i64,
    alt: &'a str,
    name: String,
    sha256: Option<(String, Vec<u8>)>,
}

pub(super) fn upload_fields(input: &Input) -> Result<UploadFields<'_>> {
    let mime = input.str("mime").unwrap_or_default();
    let (ty, width, height) = upload_type(input)?;
    let alt_text = input.str("alt").unwrap_or_default();
    alt(alt_text)?;
    let name = key_name(input.str("name").unwrap_or_default())?;
    let sha256 = input.str("sha256").map(sha256_field).transpose()?;
    Ok(UploadFields {
        mime,
        ty,
        width,
        height,
        alt: alt_text,
        name,
        sha256,
    })
}

/// What goes to R2: the bytes the Worker holds, or the request body itself.
pub(super) enum Payload {
    Bytes(Vec<u8>),
    Stream(worker::web_sys::ReadableStream),
}

/// Reserves the day's bytes, puts the object, then the row (deleting the object if the row
/// fails), as every upload does. `hash` is the hash R2 checks and whether the row keeps it.
#[allow(clippy::too_many_arguments)]
pub(super) async fn store(
    ctx: &Ctx,
    p: &Principal,
    user: plumblog_model::UserId,
    f: &UploadFields<'_>,
    name: String,
    mode: Mode,
    hash: (Option<(String, Vec<u8>)>, bool),
    payload: Payload,
    bytes: i64,
) -> Result<Reply> {
    let mime = f.mime;
    let (width, height) = (f.width, f.height);
    let alt_text = f.alt;
    let picture = f.ty.kind == Kind::Picture;
    let (sha256, dedupe) = hash;
    // 128 random bits: R2 keys are never listed publicly, but must not be guessable from ids.
    let mut random = [0u8; 16];
    ctx.crypto.random_bytes(&mut random)?;
    let key = format!("media/{}/{name}", base64url::encode(&random));
    let r2 = bucket(ctx)?;
    let day = reserve(ctx, p, bytes).await?;
    let data = match payload {
        Payload::Bytes(b) => worker::Data::Bytes(b),
        Payload::Stream(s) => worker::Data::ReadableStream(s),
    };
    let mut put = r2.put(key.clone(), data).http_metadata(HttpMetadata {
        content_type: Some(mime.to_owned()),
        ..HttpMetadata::default()
    });
    if let Some((_, sum)) = &sha256 {
        put = put.sha256(sum.clone());
    }
    // A put R2 refuses stores nothing (writes are atomic), so a mismatch leaves no object
    // and its reservation is given back.
    if let Err(e) = put.execute().await {
        release(&ctx.store, ctx.request_id.as_str(), day, bytes).await;
        return Err(if sha256.is_some() && checksum_mismatch(&e) {
            invalid("sha256", "not the SHA-256 of the body")
        } else {
            Error::new(ErrorCode::Storage, format!("R2 put {key}: {e}"))
        });
    }
    let new = NewMedia {
        r2_key: key.clone(),
        mime: mime.to_owned(),
        bytes,
        width,
        height,
        alt: alt_text.to_owned(),
        variants_json: "[]".to_owned(),
        uploaded_by: Some(user),
        created_at: ctx.now,
        sha256: sha256.filter(|_| dedupe).map(|(hex, _)| hex),
        // Mode::All handles every upload type (`every_upload_type_is_stripped_whole`), so the
        // stored body is proven free of all metadata; the mark rides the insert itself.
        // Only a picture is scrubbed: a file is never marked clean (its metadata stays).
        stripped: picture && mode == Mode::All,
    };
    let removed = || async {
        if let Err(r2e) = r2.delete(key.clone()).await {
            worker::console_error!(
                "[{}] media upload: row failed and R2 object {key} is left behind: {r2e}",
                ctx.request_id.as_str()
            );
        }
    };
    let id = match insert_row(&ctx.store, &new, removed).await? {
        Inserted::New(id) => id,
        // Only a row with the same `stripped` collides, and the winner is looked up by it.
        Inserted::Winner(m) => return existing(ctx, &m).await,
    };
    changed(ctx, p, "media.upload", &id.0.to_string()).await;
    let m = Media {
        id,
        r2_key: new.r2_key,
        mime: new.mime,
        bytes,
        width,
        height,
        alt: new.alt,
        variants_json: new.variants_json,
        uploaded_by: new.uploaded_by,
        created_at: new.created_at,
        sha256: new.sha256,
        stripped: new.stripped,
    };
    Ok(Reply::json(201, media_json(ctx, &m, Some(&[]))))
}
