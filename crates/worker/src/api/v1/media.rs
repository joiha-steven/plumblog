//! `/api/v1/media`: the library. An upload stores the original bytes in R2 (`MEDIA`) and a
//! row in D1; the smaller AVIF/WebP sizes are made by the admin's encoder (issue #13) and
//! stored one per call by `POST /api/v1/media/<id>/variants`.
//!
//! R2 and D1 cannot share a transaction, so each write orders them to leave at worst an
//! unreferenced R2 object, never a row without its bytes: upload writes R2 first and removes
//! the object if the row fails; delete removes the row first and the object after. Any object
//! left behind is logged with its key.

use plumblog_auth::{Crypto, base64url};
use plumblog_model::api::{
    ANONYMITY_SETTING, DEFAULT_LIMIT, FILE_UPLOAD_MAX_SETTING, INT_SETTINGS, MAX_LIMIT,
    MAX_STORED_OBJECT, UPLOAD_DAILY_BYTES_SETTING, UPLOAD_PART_BYTES,
};
use plumblog_model::image_strip::Mode;
use plumblog_model::media_types::{self, Kind};
use plumblog_model::sizes::{self, Stored};
use plumblog_model::{Error, ErrorCode, MediaId, Permission, PostId, Result, UserId, image};
use plumblog_store::{Media, MediaQuery, MediaStore, NewMedia, SettingsStore, anonymity};
use worker::js_sys::Reflect;
use worker::wasm_bindgen::JsValue;
use worker::{Bucket, HttpMetadata};

use super::{Input, Principal, changed, stored_json};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Raw, Reply};
use crate::media::variants;

const MAX_ALT: usize = 1000;
/// Longest file name kept in the R2 key.
const MAX_NAME: usize = 100;
/// Largest side accepted, a sanity bound well past any camera.
const MAX_SIDE: i64 = 1 << 16;

/// One UTC day, the period of the upload cap.
const DAY_MS: i64 = 86_400_000;

/// The daily upload cap: the `upload_daily_bytes` setting, else the plan's default.
async fn daily_cap(ctx: &Ctx) -> Result<i64> {
    let default = ctx.plan().await.limits().upload_daily_bytes;
    int_setting(ctx, UPLOAD_DAILY_BYTES_SETTING, default).await
}

/// The largest file uploaded in parts: the `media_file_max_bytes` setting, else the plan's
/// default.
pub(super) async fn file_max(ctx: &Ctx) -> Result<i64> {
    let default = ctx.plan().await.limits().file_upload_max;
    int_setting(ctx, FILE_UPLOAD_MAX_SETTING, default).await
}

/// An integer setting of [`INT_SETTINGS`], else `default`. A stored value out of range
/// (written before the check, or by hand) is logged and the default used.
async fn int_setting(ctx: &Ctx, key: &str, default: i64) -> Result<i64> {
    let Some(text) = ctx.store.get_setting(key).await? else {
        return Ok(default);
    };
    let range = INT_SETTINGS
        .iter()
        .find(|s| s.key == key)
        .map_or(0..=i64::MAX, |s| s.min..=s.max);
    match text.trim().parse::<i64>() {
        Ok(n) if range.contains(&n) => Ok(n),
        _ => {
            worker::console_error!(
                "[{}] setting {key} is not an integer in range; using the default {default}",
                ctx.request_id.as_str()
            );
            Ok(default)
        }
    }
}

/// Reserves `bytes` of today's upload cap before anything goes to R2; the day reserved on.
/// A refusal is a Worker log line, a system log entry at most once a minute per caller
/// (`v1::log_refusal`), and an error carrying the cap, what is left today and when it resets.
pub(super) async fn reserve(ctx: &Ctx, p: &Principal, bytes: i64) -> Result<i64> {
    let day = ctx.now.div_euclid(DAY_MS);
    let cap = daily_cap(ctx).await?;
    if ctx.store.reserve_upload_bytes(day, bytes, cap).await? {
        return Ok(day);
    }
    let used = ctx.store.upload_bytes(day).await?;
    worker::console_log!(
        "[{}] media.daily_quota {bytes} bytes, {used} of {cap} used",
        ctx.request_id.as_str()
    );
    super::log_refusal(ctx, p, ErrorCode::UploadQuota, UPLOAD_DAILY_BYTES_SETTING).await;
    Err(Error::new(
        ErrorCode::UploadQuota,
        format!("{bytes} bytes would pass the daily cap {cap} ({used} used today)"),
    )
    .with_number("limit_bytes", cap)
    .with_number("left_bytes", cap.saturating_sub(used).max(0))
    .with_number("resets_at", (day + 1).saturating_mul(DAY_MS)))
}

/// `GET /api/v1/media/usage`: today's use of the cap, from the same `daily_cap` the upload path
/// applies, and the largest file and part size of an upload in parts. Three D1 reads: the two
/// settings, then one `upload_usage` row by primary key.
pub async fn usage(ctx: &Ctx) -> Result<Reply> {
    let day = ctx.now.div_euclid(DAY_MS);
    let limit = daily_cap(ctx).await?;
    let file_max_bytes = file_max(ctx).await?;
    let used = ctx.store.upload_bytes(day).await?;
    Ok(Reply::json(
        200,
        object(&[
            ("used_bytes", Out::Int(used)),
            ("limit_bytes", Out::Int(limit)),
            ("left_bytes", Out::Int(limit.saturating_sub(used).max(0))),
            ("resets_at", Out::Int((day + 1).saturating_mul(DAY_MS))),
            ("file_max_bytes", Out::Int(file_max_bytes)),
            (
                "part_bytes",
                Out::Int(i64::try_from(UPLOAD_PART_BYTES).unwrap_or(i64::MAX)),
            ),
        ]),
    ))
}

/// Gives back a reservation whose R2 put stored nothing. Bytes reserved for an object that
/// was stored and later removed (a lost race, a failed row) stay counted: conservative, and
/// those paths are rare.
pub(super) async fn release<S: MediaStore>(store: &S, rid: &str, day: i64, bytes: i64) {
    if let Err(e) = store.release_upload_bytes(day, bytes).await {
        worker::console_error!(
            "[{rid}] upload cap: releasing {bytes} bytes of day {day} failed: {e}"
        );
    }
}

pub(super) fn type_refused(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::MediaTypeRefused, format!("{field}: {why}")).at(field)
}

pub(super) fn invalid(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::InvalidInput, format!("{field}: {why}")).at(field)
}

pub(super) fn bucket(ctx: &Ctx) -> Result<Bucket> {
    ctx.env
        .bucket("MEDIA")
        .map_err(|e| Error::new(ErrorCode::Internal, format!("R2 binding MEDIA: {e}")))
}

pub(super) fn alt(v: &str) -> Result<()> {
    if v.chars().count() > MAX_ALT {
        return Err(invalid("alt", "too long"));
    }
    if v.chars().any(char::is_control) {
        return Err(invalid("alt", "control character"));
    }
    Ok(())
}

/// The file name as it goes in the R2 key: lowercase ASCII letters, digits, `.`, `_` and
/// `-`, anything else one `-`; no leading or trailing `.`/`-` (no `..`, no hidden names).
pub(super) fn key_name(name: &str) -> Result<String> {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') {
            c
        } else {
            '-'
        };
        let last = out.chars().last();
        if (c == '-' || c == '.') && matches!(last, Some('-' | '.')) {
            continue;
        }
        out.push(c);
    }
    out.truncate(MAX_NAME);
    let out = out.trim_matches(|c| c == '-' || c == '.').to_owned();
    if out.is_empty() {
        return Err(invalid("name", "no usable characters"));
    }
    Ok(out)
}

fn ids_json(ids: &[PostId]) -> Out {
    let items: Vec<String> = ids.iter().map(|i| i.0.to_string()).collect();
    Out::Raw(format!("[{}]", items.join(",")))
}

fn pixels(kind: Kind, side: i64) -> Out {
    if kind == Kind::Picture {
        Out::Int(side)
    } else {
        Out::Null
    }
}

pub(super) fn media_json(ctx: &Ctx, m: &Media, usage: Option<&[PostId]>) -> String {
    let name = m.r2_key.rsplit('/').next().unwrap_or_default();
    let kind = media_types::kind_of(&m.mime);
    let mut fields = vec![
        ("id", Out::Int(m.id.0)),
        ("src", Out::Str(format!("/media/{}/{name}", m.id.0))),
        ("mime", Out::Str(m.mime.clone())),
        ("bytes", Out::Int(m.bytes)),
        ("kind", Out::Str(kind.as_str().to_owned())),
        // Files and video have no pixel size: the row keeps 1 x 1 (its CHECKs) and the API says null.
        ("width", pixels(kind, m.width)),
        ("height", pixels(kind, m.height)),
        ("alt", Out::Str(m.alt.clone())),
        (
            "variants",
            stored_json(ctx, "media.variants_json", &m.variants_json),
        ),
        (
            "uploaded_by",
            m.uploaded_by.map_or(Out::Null, |u| Out::Int(u.0)),
        ),
        ("created_at", Out::Int(m.created_at)),
        // Computed from `variants`, never stored: the rule is `plumblog_model::sizes`.
        ("missing_sizes", Out::Bool(lacks_sizes(m))),
    ];
    if let Some(ids) = usage {
        fields.push(("usage", ids_json(ids)));
    }
    object(&fields)
}

/// Whether the item lacks sizes by the shared rule. A `variants_json` this code cannot read
/// counts as lacking (the response shows it as `null` and logs it): the owner can make sizes again.
pub(crate) fn lacks_sizes(m: &Media) -> bool {
    // A file or video has no pixels and never gets sizes; its 1 x 1 row is not a tiny picture.
    if media_types::kind_of(&m.mime) != Kind::Picture {
        return false;
    }
    match variants(&m.variants_json) {
        Ok(list) => {
            let stored: Vec<Stored> = list
                .iter()
                .map(|v| Stored {
                    mime: &v.mime,
                    width: v.width,
                    height: (v.height > 0).then_some(v.height),
                })
                .collect();
            sizes::lacks_sizes(m.width, m.height, &stored)
        }
        Err(_) => true,
    }
}

fn decode_cursor(text: &str) -> Result<(i64, MediaId)> {
    let bad = || invalid("cursor", "not a cursor of this listing");
    let raw = String::from_utf8(base64url::decode(text).ok_or_else(bad)?).map_err(|_| bad())?;
    let (at, id) = raw.split_once('.').ok_or_else(bad)?;
    let at: i64 = at.parse().map_err(|_| bad())?;
    let id: i64 = id.parse().map_err(|_| bad())?;
    if id <= 0 {
        return Err(bad());
    }
    Ok((at, MediaId(id)))
}

/// Rows read per query while looking for items without sizes, and the most queries one request
/// makes: the rule needs the JSON, so rows are filtered here, and a request stays cheap
/// (at most 3 reads, 300 rows) however few rows match.
const SCAN_PAGE: u32 = MAX_LIMIT;
const SCAN_READS: usize = 3;

fn cursor_of(m: &Media) -> (i64, MediaId) {
    (m.created_at, m.id)
}

/// Up to `limit` items that lack sizes, newest first, from `base` on, and the keyset position
/// to continue from (`None` when nothing is left). The position is the last row looked at, so
/// a page can be short or empty while more follow: the caller follows the cursor.
async fn scan_missing<S: MediaStore>(
    store: &S,
    base: MediaQuery,
    limit: usize,
) -> Result<(Vec<Media>, Option<(i64, MediaId)>)> {
    let mut q = MediaQuery {
        // One more row says whether the page was the last.
        limit: SCAN_PAGE + 1,
        ..base
    };
    let mut items = Vec::new();
    for _ in 0..SCAN_READS {
        let mut rows = store.list_media(q).await?;
        let more = rows.len() > SCAN_PAGE as usize;
        rows.truncate(SCAN_PAGE as usize);
        for (i, m) in rows.iter().enumerate() {
            if lacks_sizes(m) {
                items.push(m.clone());
                if items.len() == limit {
                    let rest = more || i + 1 < rows.len();
                    return Ok((items, rest.then(|| cursor_of(m))));
                }
            }
        }
        match rows.last() {
            Some(last) if more => q.before = Some(cursor_of(last)),
            _ => return Ok((items, None)),
        }
    }
    Ok((items, q.before))
}

/// `GET /api/v1/media`: newest first, keyset-paged; `missing_alt`, `unused` and
/// `missing_sizes` filter. With `missing_sizes` a page may hold fewer than `limit` items (even
/// none) while `next_cursor` is set: follow it until it is null.
pub async fn list(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let limit = input.int("limit").unwrap_or(i64::from(DEFAULT_LIMIT));
    let limit = u32::try_from(limit)
        .ok()
        .filter(|l| (1..=MAX_LIMIT).contains(l))
        .ok_or_else(|| invalid("limit", "1-100"))?;
    let mut q = MediaQuery {
        before: input.str("cursor").map(decode_cursor).transpose()?,
        missing_alt_only: input.bool("missing_alt").unwrap_or(false),
        unused_only: input.bool("unused").unwrap_or(false),
        kinds: input
            .str("kind")
            .map(|k| {
                media_types::KindSet::parse(k)
                    .ok_or_else(|| invalid("kind", "picture, file, video, comma-separated"))
            })
            .transpose()?,
        // One more row than asked says whether another page exists.
        limit: limit + 1,
    };
    let (rows, next) = if input.bool("missing_sizes").unwrap_or(false) {
        scan_missing(&ctx.store, q, limit as usize).await?
    } else {
        let mut rows = ctx.store.list_media(q).await?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        q.before = rows.last().filter(|_| more).map(cursor_of);
        (rows, q.before)
    };
    let next = next.map_or(Out::Null, |(at, id)| {
        Out::Str(base64url::encode(format!("{at}.{}", id.0).as_bytes()))
    });
    let items: Vec<String> = rows.iter().map(|m| media_json(ctx, m, None)).collect();
    Ok(Reply::json(
        200,
        object(&[
            ("media", Out::Raw(format!("[{}]", items.join(",")))),
            ("next_cursor", next),
        ]),
    ))
}

/// Ids among `ids` (media a published post shows) whose item lacks sizes, ascending. One read;
/// ids with no row are skipped.
pub async fn missing_sizes_of<S: MediaStore>(store: &S, ids: &[i64]) -> Result<Vec<i64>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<MediaId> = ids.iter().copied().map(MediaId).collect();
    let mut out: Vec<i64> = store
        .media_by_ids(&ids)
        .await?
        .iter()
        .filter(|m| lacks_sizes(m))
        .map(|m| m.id.0)
        .collect();
    out.sort_unstable();
    Ok(out)
}

/// `GET /api/v1/media/<id>`, with the posts that use it.
pub async fn get(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let m = ctx.store.get_media(MediaId(input.id())).await?;
    let usage = ctx.store.media_usage(m.id).await?;
    Ok(Reply::json(200, media_json(ctx, &m, Some(&usage))))
}

/// `GET /api/v1/media/<id>/original`: the stored bytes, streamed from R2 to the client by the
/// runtime. An object whose size is not the row's, or over the largest stored object, is refused: it was
/// not written by this API, so it is not served as if it were.
pub async fn original(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let m = ctx.store.get_media(MediaId(input.id())).await?;
    let rid = ctx.request_id.as_str();
    // Uploads only accept the types of `media_types::TYPES`; a row holding anything else (HTML)
    // was written around the API and must never be served from the site's origin.
    if media_types::find(&m.mime).is_none() {
        return Err(Error::new(
            ErrorCode::Storage,
            format!(
                "media {}: stored mime {:?} is not an accepted media type",
                m.id.0, m.mime
            ),
        ));
    }
    let obj = bucket(ctx)?
        .get(m.r2_key.clone())
        .execute()
        .await
        .map_err(|e| Error::new(ErrorCode::Storage, format!("R2 get {}: {e}", m.r2_key)))?;
    let Some(obj) = obj else {
        // The row points at bytes that are gone (removed outside the API): log the key so
        // the next agent can find the object.
        worker::console_error!(
            "[{rid}] media {}: R2 object {} is missing",
            m.id.0,
            m.r2_key
        );
        return Err(Error::new(
            ErrorCode::NotFound,
            format!("media {} has no R2 object", m.id.0),
        ));
    };
    let size = obj.size();
    let cap = u64::try_from(MAX_STORED_OBJECT).unwrap_or(u64::MAX);
    if u64::try_from(m.bytes).ok() != Some(size) || size > cap {
        return Err(Error::new(
            ErrorCode::Storage,
            format!(
                "media {}: R2 object {} is {size} bytes, row says {} (cap {cap})",
                m.id.0, m.r2_key, m.bytes
            ),
        ));
    }
    let body = obj
        .body()
        .ok_or_else(|| {
            Error::new(
                ErrorCode::Storage,
                format!("media {}: R2 object {} has no body", m.id.0, m.r2_key),
            )
        })?
        .response_body()
        .map_err(|e| Error::new(ErrorCode::Storage, format!("R2 body {}: {e}", m.r2_key)))?;
    Ok(Reply::raw(Raw {
        body,
        mime: m.mime,
        length: size,
        page: None,
    }))
}

/// The `sha256` query field: 64 lowercase hex characters, as text and as the 32 bytes R2
/// checks the body against.
pub(super) fn sha256_field(text: &str) -> Result<(String, Vec<u8>)> {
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
const R2_BAD_DIGEST: f64 = 10_037.0;

/// R2 refused the put because the body is not the `sha256` the client named. Two signals,
/// because the runtimes differ: R2's numeric error `code` 10037 is the stable one where the
/// error carries it (`worker` keeps `code` only as a string, so it is read from the original
/// value); local workerd throws a plain `Error` with no `code` (checked in worker-test) whose
/// message says "The SHA-256 checksum you specified did not match what we received".
fn checksum_mismatch(e: &worker::Error) -> bool {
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
enum Inserted {
    New(MediaId),
    /// An identical upload by the same caller got its row in first.
    Winner(Media),
}

/// Inserts the upload's row. On any failure `remove_object` deletes this request's R2 object,
/// so no bytes stay without a row; when the failure is a `Conflict` on `sha256` (an identical
/// upload by the same caller won the race), the winner is returned instead of the error.
async fn insert_row<S: MediaStore, F: Future<Output = ()>>(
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
pub(super) async fn existing(ctx: &Ctx, m: &Media) -> Result<Reply> {
    let usage = ctx.store.media_usage(m.id).await?;
    Ok(Reply::json(200, media_json(ctx, m, Some(&usage))))
}

/// Most sizes one item keeps: four widths in two formats.
const MAX_VARIANTS: usize = 8;
/// The types a size may be, with the extension its R2 key gets.
const VARIANT_TYPES: &[(&str, &str)] = &[("image/avif", "avif"), ("image/webp", "webp")];

/// Where a new size would go in an item's list.
#[derive(Debug, PartialEq, Eq)]
enum Slot {
    /// Not there yet: the `variants_json` with it appended.
    Free(String),
    /// The same bytes are there already (a retry).
    Same,
    /// This (mime, width) holds other bytes.
    Taken,
    Full,
}

/// Where `entry` (one encoded JSON object) for (mime, width, sha256) goes in `text`.
fn slot(text: &str, mime: &str, width: i64, sha: &str, entry: &str) -> Result<Slot> {
    let list = variants(text).map_err(|why| Error::new(ErrorCode::Storage, why))?;
    if let Some(v) = list.iter().find(|v| v.mime == mime && v.width == width) {
        return Ok(if v.sha256 == sha {
            Slot::Same
        } else {
            Slot::Taken
        });
    }
    if list.len() >= MAX_VARIANTS {
        return Ok(Slot::Full);
    }
    // Appended as text, so fields this code does not know are kept as stored.
    Ok(Slot::Free(match text.trim().strip_suffix(']') {
        Some(head) if !list.is_empty() => format!("{head},{entry}]"),
        _ => format!("[{entry}]"),
    }))
}

/// `media/<random>/heron.jpg` -> `media/<random>/heron-480-<sha256>.avif`. The full hash keeps
/// two encodings of one (mime, width) in separate objects, so a lost race removes only its own
/// (a shorter prefix can be made to collide).
fn variant_key(original: &str, width: i64, sha: &str, ext: &str) -> String {
    let (dir, name) = original.rsplit_once('/').unwrap_or(("", original));
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let dir = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    format!("{dir}{stem}-{width}-{sha}.{ext}")
}

/// The item, when the caller may change it (delete it, add a size): their own upload, else
/// `media.delete_any`, which an item whose uploader was deleted needs too.
pub async fn owned(ctx: &Ctx, p: &Principal, id: MediaId) -> Result<Media> {
    let user = p.require(Permission::UploadMedia)?;
    let m = ctx.store.get_media(id).await?;
    // The row may change after this read, but harmlessly: ids are AUTOINCREMENT (never
    // reused) and `uploaded_by` only ever changes to NULL (user deletion), which would only
    // have made this check stricter.
    if m.uploaded_by != Some(user.id) {
        p.require(Permission::DeleteAnyMedia)?;
    }
    Ok(m)
}

fn taken() -> Error {
    Error::new(
        ErrorCode::Conflict,
        "this mime and width already hold other bytes",
    )
    .at("width")
}

fn full() -> Error {
    Error::new(
        ErrorCode::Conflict,
        format!("an item keeps at most {MAX_VARIANTS} sizes"),
    )
    .at("variants")
}

/// A size as checked against its original, ready to store.
struct NewVariant {
    mime: &'static str,
    width: i64,
    key: String,
    /// Its `variants_json` entry.
    entry: String,
    hex: String,
    sum: Vec<u8>,
}

/// The input checks of a new size: an upload's (type, magic bytes, header size, `sha256`),
/// then in the original's aspect within one pixel of rounding, at a width it allows.
fn new_variant(
    m: &Media,
    input: &Input,
    body: &[u8],
    (hex, sum): (String, Vec<u8>),
) -> Result<NewVariant> {
    let want = input.str("mime").unwrap_or_default();
    let (mime, ext) = *VARIANT_TYPES
        .iter()
        .find(|(t, _)| *t == want)
        .ok_or_else(|| invalid("mime", "image/avif or image/webp"))?;
    let width = input.int("width").unwrap_or(0);
    let height = input.int("height").unwrap_or(0);
    for (field, v) in [("width", width), ("height", height)] {
        if !(1..=MAX_SIDE).contains(&v) {
            return Err(invalid(field, "1-65536"));
        }
    }
    if image::sniff(body) != Some(mime) {
        return Err(invalid("mime", "the bytes are not this type"));
    }
    if !image::size_matches(mime, body, width, height) {
        return Err(invalid("width", "not the size in the image header"));
    }
    // A JPEG or AVIF original (EXIF orientation, `irot`) may be stored in header order, a
    // quarter turn from the display order the browser encodes in: either orientation's
    // aspect then, within 1 px. The width is a standard one no wider than that orientation,
    // or exactly its width (a format conversion).
    let turns = if matches!(m.mime.as_str(), "image/jpeg" | "image/avif") {
        2
    } else {
        1
    };
    let max = [(m.width, m.height), (m.height, m.width)]
        .into_iter()
        .take(turns)
        .filter(|&(w, h)| (height * w - h * width).abs() <= w)
        .map(|(w, _)| w)
        .max()
        .ok_or_else(|| invalid("height", "not the original's aspect"))?;
    if width > max || (width != max && !sizes::WIDTHS.contains(&width)) {
        return Err(invalid(
            "width",
            "480, 960, 1600 or 2400, at most the original's width, or exactly it",
        ));
    }
    let key = variant_key(&m.r2_key, width, &hex, ext);
    let bytes = i64::try_from(body.len()).unwrap_or(i64::MAX);
    let entry = object(&[
        ("key", Out::Str(key.clone())),
        ("width", Out::Int(width)),
        ("height", Out::Int(height)),
        ("bytes", Out::Int(bytes)),
        ("mime", Out::Str(mime.to_owned())),
        ("sha256", Out::Str(hex.clone())),
    ]);
    Ok(NewVariant {
        mime,
        width,
        key,
        entry,
        hex,
        sum,
    })
}

/// Only a picture has sizes, and the bytes are the declared type: this answer comes before the
/// scrub, which reads the bytes as the declared type.
fn variant_type(m: &Media, want: &str, body: &[u8]) -> Result<()> {
    if media_types::kind_of(&m.mime) != Kind::Picture {
        return Err(type_refused("mime", "only a picture has sizes"));
    }
    if VARIANT_TYPES.iter().any(|(t, _)| *t == want) && image::sniff(body) != Some(want) {
        return Err(invalid("mime", "the bytes are not this type"));
    }
    Ok(())
}

/// `POST /api/v1/media/<id>/variants`: one smaller AVIF or WebP of the original, made by the
/// admin's encoder, checked by [`new_variant`]. One size per (mime, width): the same bytes
/// again answer 200 with the item, other bytes 409. The key is the original's with
/// `-<width>-<sha256>.<ext>`, so a retry overwrites its own object with the same bytes.
///
/// R2 first, then the row by compare and swap ([`MediaStore::replace_media_variants`]), so two
/// sizes added at once are both kept. An object is removed only when no row can name it.
pub async fn add_variant(ctx: &Ctx, p: &Principal, input: &Input, body: Vec<u8>) -> Result<Reply> {
    let m = owned(ctx, p, MediaId(input.id())).await?;
    // Before the checks, so the size entry records the bytes that are stored.
    let sha = sha256_field(input.str("sha256").unwrap_or_default())?;
    variant_type(&m, input.str("mime").unwrap_or_default(), &body)?;
    let mode = strip_mode(ctx).await?;
    // A size not stripped whole clears the row's `stripped` mark when it lands.
    let whole = mode == Mode::All;
    let (body, sha, _) = clean(
        ctx,
        mode,
        input.str("mime").unwrap_or_default(),
        body,
        Some(sha),
    )
    .await?;
    let sha = sha.ok_or_else(|| invalid("sha256", "64 lowercase hex characters"))?;
    let NewVariant {
        mime,
        width,
        key,
        entry,
        hex,
        sum,
    } = new_variant(&m, input, &body, sha)?;
    // Refused before the put where the row already says so, so nothing is written.
    match slot(&m.variants_json, mime, width, &hex, &entry)? {
        Slot::Free(_) => {}
        Slot::Same => return answer(ctx, &m, 200).await,
        Slot::Taken => return Err(taken()),
        Slot::Full => return Err(full()),
    }
    let r2 = bucket(ctx)?;
    let rid = ctx.request_id.as_str();
    let bytes = i64::try_from(body.len()).unwrap_or(i64::MAX);
    let day = reserve(ctx, p, bytes).await?;
    let put = r2
        .put(key.clone(), body)
        .http_metadata(HttpMetadata {
            content_type: Some(mime.to_owned()),
            ..HttpMetadata::default()
        })
        .sha256(sum)
        .execute()
        .await;
    if let Err(e) = put {
        release(&ctx.store, rid, day, bytes).await;
        return Err(if checksum_mismatch(&e) {
            invalid("sha256", "not the SHA-256 of the body")
        } else {
            Error::new(ErrorCode::Storage, format!("R2 put {key}: {e}"))
        });
    }
    let remove = || async {
        if let Err(e) = r2.delete(key.clone()).await {
            worker::console_error!(
                "[{rid}] media {}: R2 object {key} is left behind: {e}",
                m.id.0
            );
        }
    };
    let mut cur = m.clone();
    // Each lost swap means another size was added, and there are at most MAX_VARIANTS.
    for _ in 0..=MAX_VARIANTS {
        let next = match slot(&cur.variants_json, mime, width, &hex, &entry)? {
            Slot::Free(next) => next,
            // A retry of these bytes won the race: the object holds them either way.
            Slot::Same => return answer(ctx, &cur, 200).await,
            // Other bytes won this (mime, width), or the list filled up. Entries are never
            // removed while the item exists, and the key holds this request's full hash, which
            // the winner's other bytes cannot share, so no row can come to name this object.
            Slot::Taken => {
                remove().await;
                return Err(taken());
            }
            Slot::Full => {
                remove().await;
                return Err(full());
            }
        };
        crate::test_hooks::pause(ctx, "variant:before_swap").await;
        match ctx
            .store
            .replace_media_variants_at(m.id, &m.r2_key, &cur.variants_json, &next, whole)
            .await
        {
            Ok(()) => {
                changed(ctx, p, "media.variant", &m.id.0.to_string()).await;
                cur.variants_json = next;
                return answer(ctx, &cur, 201).await;
            }
            Err(e) if e.code == ErrorCode::Conflict => {
                cur = match ctx.store.get_media(m.id).await {
                    Ok(row) => row,
                    Err(e) => return Err(gone(e, remove, rid, &key).await),
                };
            }
            Err(e) => return Err(gone(e, remove, rid, &key).await),
        }
    }
    Err(Error::new(
        ErrorCode::Storage,
        format!("media {}: variants kept changing", m.id.0),
    ))
}

/// A failed row write: the object goes only when the row is gone or was cleaned meanwhile
/// (`replace_media_variants_at`): nothing can name the key then. On any other failure the row
/// may still come to name it, so it stays and is logged.
async fn gone<F: Future<Output = ()>>(
    e: Error,
    remove: impl FnOnce() -> F,
    rid: &str,
    key: &str,
) -> Error {
    if matches!(e.code, ErrorCode::NotFound | ErrorCode::MediaCleanConflict) {
        remove().await;
    } else {
        worker::console_error!(
            "[{rid}] media variant: row write failed, R2 object {key} kept: {}",
            e.detail
        );
    }
    e
}

/// The item with its usage, as a variant add answers it.
async fn answer(ctx: &Ctx, m: &Media, status: u16) -> Result<Reply> {
    let usage = ctx.store.media_usage(m.id).await?;
    Ok(Reply::json(status, media_json(ctx, m, Some(&usage))))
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
async fn clean(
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
pub(super) fn stored_name(ctx: &Ctx, mode: Mode, name: &str, mime: &str) -> Result<String> {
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
pub(super) fn random_stem(ctx: &Ctx) -> Result<String> {
    let mut r = [0u8; 8];
    ctx.crypto.random_bytes(&mut r)?;
    Ok(base64url::hex(&r))
}

/// The file extension a random name gets for `mime`.
pub(super) fn ext_of(mime: &str) -> &'static str {
    media_types::find(mime).map_or("img", |t| t.ext)
}

/// The caller's row with hash `sha256` that may answer the upload. While anonymity mode is on
/// only a row the server stripped may: one stored while it was off keeps its real name and
/// metadata. Such a row and its stripped copy may share the hash (bytes with nothing to strip);
/// the unique index includes `stripped`, so both are stored with it and a retry finds its own.
async fn reusable_match(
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
fn upload_type(input: &Input) -> Result<(&'static media_types::MediaType, i64, i64)> {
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
fn vet_body(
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
struct UploadFields<'a> {
    mime: &'a str,
    ty: &'static media_types::MediaType,
    width: i64,
    height: i64,
    alt: &'a str,
    name: String,
    sha256: Option<(String, Vec<u8>)>,
}

fn upload_fields(input: &Input) -> Result<UploadFields<'_>> {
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
enum Payload {
    Bytes(Vec<u8>),
    Stream(worker::web_sys::ReadableStream),
}

/// Reserves the day's bytes, puts the object, then the row (deleting the object if the row
/// fails), as every upload does. `hash` is the hash R2 checks and whether the row keeps it.
#[allow(clippy::too_many_arguments)]
async fn store(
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

/// `PATCH /api/v1/media/<id>`: the alt text (`""` marks it missing).
pub async fn update(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::UploadMedia)?;
    let text = input.str("alt").unwrap_or_default();
    alt(text)?;
    let id = MediaId(input.id());
    ctx.store.set_media_alt(id, text).await?;
    changed(ctx, p, "media.alt", &id.0.to_string()).await;
    get(ctx, input).await
}

/// `DELETE /api/v1/media/<id>`: another uploader's (or an orphan's) needs `media.delete_any`;
/// refused while posts use it (409 with their ids).
pub async fn delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    // Ownership before the in-use check, so a refused caller learns nothing about usage.
    let m = owned(ctx, p, MediaId(input.id())).await?;
    let variants = match ctx.store.delete_media(m.id).await {
        Ok(text) => text,
        Err(e) if e.code != ErrorCode::Conflict => return Err(e),
        Err(_) => {
            let usage = ctx.store.media_usage(m.id).await?;
            worker::console_warn!(
                "[{}] media {} in use by {} posts",
                ctx.request_id.as_str(),
                m.id.0,
                usage.len()
            );
            return Ok(Reply::json(
                409,
                object(&[
                    ("error", Out::Str(ErrorCode::Conflict.as_str().to_owned())),
                    ("posts", ids_json(&usage)),
                ]),
            ));
        }
    };
    // The sizes as the delete found them, so one added after the read above goes too.
    let mut keys = vec![m.r2_key.clone()];
    let mut left = Vec::new();
    match crate::media::variants(&variants) {
        Ok(list) => keys.extend(list.into_iter().map(|v| v.key)),
        Err(why) => left.push(format!("its sizes ({why}): {variants}")),
    }
    match bucket(ctx) {
        Ok(r2) => {
            for key in keys {
                if let Err(e) = r2.delete(key.clone()).await {
                    left.push(format!("{key}: {e}"));
                }
            }
        }
        Err(e) => left.push(format!("{}: {e}", keys.join(", "))),
    }
    let action = if left.is_empty() {
        "media.delete"
    } else {
        // The row is gone, so the objects are unreachable: log the keys for a cleanup.
        worker::console_error!(
            "[{}] media {} deleted but R2 objects are left behind: {}",
            ctx.request_id.as_str(),
            m.id.0,
            left.join("; ")
        );
        "media.delete_r2_left"
    };
    changed(ctx, p, action, &m.id.0.to_string()).await;
    Ok(Reply::empty())
}

#[cfg(test)]
mod tests {
    use super::{Slot, VARIANT_TYPES, decode_cursor, key_name, slot, variant_key};

    /// An upload or size stored while the mode is on is marked `stripped` from the mode alone,
    /// so every accepted type must have a `Mode::All` walker: an unknown type passes through
    /// unchanged (`Ok`), a known one refuses bytes it cannot walk.
    #[test]
    fn every_upload_type_is_stripped_whole() {
        use plumblog_model::image_strip::{Mode, strip_with};
        let types = plumblog_model::api::MEDIA_MIMES
            .iter()
            .chain(VARIANT_TYPES.iter().map(|(t, _)| t));
        for mime in types {
            assert!(strip_with(mime, b"", Mode::All).is_err(), "{mime}");
        }
        assert!(strip_with("image/x-new", b"", Mode::All).is_ok());
    }

    #[test]
    fn key_names() {
        assert_eq!(key_name("Heron.JPG").unwrap(), "heron.jpg");
        assert_eq!(key_name("../../etc/passwd").unwrap(), "etc-passwd");
        assert_eq!(key_name("a b  \u{1ea3}nh.png").unwrap(), "a-b-nh.png");
        assert_eq!(key_name(".hidden").unwrap(), "hidden");
        assert!(key_name("...").is_err());
        assert!(key_name("").is_err());
        assert_eq!(key_name(&"x".repeat(300)).unwrap().len(), 100);
    }

    #[test]
    fn variant_keys() {
        let h = "0123456789abcdef";
        assert_eq!(
            variant_key("media/abc/heron.jpg", 480, h, "avif"),
            "media/abc/heron-480-0123456789abcdef.avif"
        );
        assert_eq!(
            variant_key("media/abc/a.b.png", 960, h, "webp"),
            "media/abc/a.b-960-0123456789abcdef.webp"
        );
        assert_eq!(
            variant_key("media/abc/raw", 480, h, "avif"),
            "media/abc/raw-480-0123456789abcdef.avif"
        );
        assert_eq!(
            variant_key("o/1.jpg", 2, h, "avif"),
            "o/1-2-0123456789abcdef.avif"
        );
    }

    /// The loser of a race for one (mime, width) removes its own object, so its key must
    /// never be the winner's: hashes sharing a prefix (made to, or by chance) still differ.
    #[test]
    fn keys_of_other_bytes_never_collide() {
        let a = format!("deadbeef{}", "0".repeat(56));
        let b = format!("deadbeef{}", "1".repeat(56));
        assert_ne!(
            variant_key("media/abc/heron.jpg", 480, &a, "avif"),
            variant_key("media/abc/heron.jpg", 480, &b, "avif")
        );
    }

    #[test]
    fn slots() {
        let e = r#"{"key":"k","mime":"image/avif","width":480,"sha256":"aa"}"#;
        let one = format!("[{e}]");
        assert_eq!(
            slot("[]", "image/avif", 480, "aa", e).unwrap(),
            Slot::Free(one.clone())
        );
        assert_eq!(
            slot("{}", "image/avif", 480, "aa", e).unwrap(),
            Slot::Free(one.clone())
        );
        assert_eq!(slot(&one, "image/avif", 480, "aa", e).unwrap(), Slot::Same);
        assert_eq!(slot(&one, "image/avif", 480, "bb", e).unwrap(), Slot::Taken);
        let w = r#"{"key":"w","mime":"image/webp","width":480,"x":[1]}"#;
        assert_eq!(
            slot(&format!("[ {w} ]"), "image/avif", 480, "aa", e).unwrap(),
            Slot::Free(format!("[ {w} ,{e}]"))
        );
        let eight: Vec<String> = (1..=8)
            .map(|i| format!(r#"{{"key":"k{i}","mime":"image/avif","width":{i}}}"#))
            .collect();
        let full = format!("[{}]", eight.join(","));
        assert_eq!(slot(&full, "image/avif", 480, "aa", e).unwrap(), Slot::Full);
        assert_eq!(slot(&full, "image/avif", 3, "", e).unwrap(), Slot::Same);
        for bad in ["", "3", r#"["x"]"#, r#"[{"key":"k"}]"#] {
            assert!(slot(bad, "image/avif", 480, "aa", e).is_err(), "{bad}");
        }
    }

    #[test]
    fn cursors() {
        let c = plumblog_auth::base64url::encode(b"17.4");
        assert_eq!(decode_cursor(&c).unwrap().1.0, 4);
        for bad in ["", "!", "MTc", "MTcuMA"] {
            assert!(decode_cursor(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod insert_tests {
    use std::cell::Cell;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use plumblog_model::ErrorCode;
    use plumblog_store::memory::MemoryStore;
    use plumblog_store::{MediaStore, NewMedia, NewUser, UserStore};

    use super::{Inserted, SCAN_PAGE, SCAN_READS, insert_row, missing_sizes_of, scan_missing};
    use plumblog_model::MediaId;
    use plumblog_store::MediaQuery;

    /// The memory store never awaits, so one poll finishes.
    fn run<F: Future>(f: F) -> F::Output {
        match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("memory store future was pending"),
        }
    }

    fn upload(key: &str, user: plumblog_model::UserId, sha256: Option<&str>) -> NewMedia {
        NewMedia {
            r2_key: key.to_owned(),
            mime: "image/png".to_owned(),
            bytes: 1,
            width: 1,
            height: 1,
            alt: String::new(),
            variants_json: "[]".to_owned(),
            uploaded_by: Some(user),
            created_at: 1,
            sha256: sha256.map(str::to_owned),
            stripped: false,
        }
    }

    fn store() -> (MemoryStore, plumblog_model::UserId) {
        let db = MemoryStore::default();
        let user = run(db.create_user(NewUser {
            login: "w".to_owned(),
            slug: "w".to_owned(),
            display_name: "W".to_owned(),
            bio: String::new(),
            role: plumblog_model::Role::Writer,
            password_hash: None,
            created_at: 1,
        }))
        .unwrap();
        (db, user)
    }

    /// The loser of two identical uploads: its insert conflicts on `sha256`, its own object
    /// is removed and the winner's item comes back.
    #[test]
    fn a_lost_race_removes_the_object_and_returns_the_winner() {
        let (db, user) = store();
        let hash = "ab".repeat(32);
        let won = run(db.create_media(upload("media/a/x.png", user, Some(&hash)))).unwrap();
        let removed = Cell::new(0);
        let got = run(insert_row(
            &db,
            &upload("media/b/x.png", user, Some(&hash)),
            || async { removed.set(removed.get() + 1) },
        ))
        .unwrap();
        assert_eq!(removed.get(), 1, "the loser's R2 object is deleted");
        match got {
            Inserted::Winner(m) => assert_eq!((m.id, m.r2_key.as_str()), (won, "media/a/x.png")),
            Inserted::New(id) => panic!("expected the winner, got a new item {id:?}"),
        }
    }

    #[test]
    fn a_new_row_keeps_its_object() {
        let (db, user) = store();
        let removed = Cell::new(0);
        let got = run(insert_row(
            &db,
            &upload("media/a/x.png", user, Some(&"cd".repeat(32))),
            || async { removed.set(removed.get() + 1) },
        ))
        .unwrap();
        assert!(matches!(got, Inserted::New(_)), "{got:?}");
        assert_eq!(removed.get(), 0);
    }

    /// Any other failure (here a duplicate R2 key, no hash) removes the object and is the error.
    #[test]
    fn another_failure_removes_the_object_and_is_returned() {
        let (db, user) = store();
        run(db.create_media(upload("media/a/x.png", user, None))).unwrap();
        let removed = Cell::new(0);
        let err = run(insert_row(
            &db,
            &upload("media/a/x.png", user, None),
            || async {
                removed.set(removed.get() + 1);
            },
        ))
        .unwrap_err();
        assert_eq!((err.code, err.field), (ErrorCode::Conflict, None));
        assert_eq!(removed.get(), 1);
    }

    /// A 1000 x 700 item at `at`, sized (480 and 960, both types) or not.
    fn sized_item(key: &str, at: i64, sized: bool) -> NewMedia {
        let mut m = upload(key, plumblog_model::UserId(1), None);
        (m.width, m.height, m.created_at) = (1000, 700, at);
        if sized {
            let one = |mime: &str, w: i64, h: i64| {
                format!(r#"{{"key":"k","mime":"{mime}","width":{w},"height":{h}}}"#)
            };
            m.variants_json = format!(
                "[{}]",
                [
                    one("image/avif", 480, 336),
                    one("image/webp", 480, 336),
                    one("image/avif", 960, 672),
                    one("image/webp", 960, 672),
                ]
                .join(",")
            );
        }
        m
    }

    fn idx(i: usize) -> i64 {
        i64::try_from(i).unwrap()
    }

    fn all() -> MediaQuery {
        MediaQuery {
            before: None,
            missing_alt_only: false,
            unused_only: false,
            kinds: None,
            limit: 0,
        }
    }

    /// Following the cursor lists every unsized item once, in order, however the pages fall.
    #[test]
    fn missing_sizes_pages_follow_the_cursor() {
        let (db, _) = store();
        // Newest first: S U S U U S U (S = sized, U = unsized).
        let pattern = [true, false, true, false, false, true, false];
        let mut unsized_ids = Vec::new();
        for (i, sized) in pattern.iter().enumerate() {
            let at = 100 - idx(i);
            let id = run(db.create_media(sized_item(&format!("m/{i}.png"), at, *sized))).unwrap();
            if !sized {
                unsized_ids.push(id);
            }
        }
        for limit in [1, 2, 3, 10] {
            let (mut seen, mut before, mut pages) = (Vec::new(), None, 0);
            loop {
                let q = MediaQuery { before, ..all() };
                let (items, next) = run(scan_missing(&db, q, limit)).unwrap();
                assert!(
                    items.len() <= limit,
                    "limit {limit}: page of {}",
                    items.len()
                );
                seen.extend(items.iter().map(|m| m.id));
                pages += 1;
                match next {
                    Some(c) => before = Some(c),
                    None => break,
                }
                assert!(pages < 20, "limit {limit}: the cursor does not advance");
            }
            assert_eq!(seen, unsized_ids, "limit {limit}");
        }
    }

    /// A request reads at most `SCAN_READS` pages of rows: a sea of sized items gives a short
    /// (here empty) page with a cursor at the last row scanned, and the next call goes on.
    #[test]
    fn missing_sizes_scan_is_bounded() {
        let (db, _) = store();
        let sized = SCAN_PAGE as usize * SCAN_READS + 50;
        for i in 0..sized {
            run(db.create_media(sized_item(&format!("s/{i}.png"), 10_000 - idx(i), true))).unwrap();
        }
        let old = run(db.create_media(sized_item("u/old.png", 1, false))).unwrap();
        let (items, next) = run(scan_missing(&db, all(), 5)).unwrap();
        assert!(items.is_empty(), "the unsized one is past the bound");
        let (at, id) = next.expect("more rows follow, so a cursor");
        assert_eq!(
            at,
            10_000 - (i64::from(SCAN_PAGE) * idx(SCAN_READS) - 1),
            "last row scanned"
        );
        assert!(id.0 > 0);
        let (items, next) = run(scan_missing(
            &db,
            MediaQuery {
                before: next,
                ..all()
            },
            5,
        ))
        .unwrap();
        assert_eq!(items.iter().map(|m| m.id).collect::<Vec<_>>(), vec![old]);
        assert_eq!(next, None);
    }

    /// Stopping at `limit` inside a page continues right after the last item returned.
    #[test]
    fn missing_sizes_cursor_is_the_last_item_returned() {
        let (db, _) = store();
        let ids: Vec<MediaId> = (0..4usize)
            .map(|i| {
                run(db.create_media(sized_item(&format!("m/{i}.png"), 50 - idx(i), false))).unwrap()
            })
            .collect();
        let (items, next) = run(scan_missing(&db, all(), 2)).unwrap();
        assert_eq!(items.iter().map(|m| m.id).collect::<Vec<_>>(), ids[..2]);
        assert_eq!(next, Some((49, ids[1])));
        let (items, next) = run(scan_missing(
            &db,
            MediaQuery {
                before: next,
                ..all()
            },
            2,
        ))
        .unwrap();
        assert_eq!(items.iter().map(|m| m.id).collect::<Vec<_>>(), ids[2..]);
        assert_eq!(next, None, "the second page ends the list");
    }

    /// Only the unsized among the asked ids come back; unknown ids are skipped.
    #[test]
    fn the_unsized_among_a_posts_media() {
        let (db, _) = store();
        let a = run(db.create_media(sized_item("a.png", 3, true))).unwrap();
        let b = run(db.create_media(sized_item("b.png", 2, false))).unwrap();
        let c = run(db.create_media(sized_item("c.png", 1, false))).unwrap();
        let got = run(missing_sizes_of(&db, &[c.0, 9_999, a.0, b.0])).unwrap();
        assert_eq!(got, vec![b.0, c.0]);
        assert!(run(missing_sizes_of(&db, &[a.0])).unwrap().is_empty());
        assert!(run(missing_sizes_of(&db, &[])).unwrap().is_empty());
    }
}
