//! Cleaning an existing media item for anonymity mode (docs/ARCHITECTURE.md, Anonymity mode,
//! "Cleaning existing media"; docs/decisions/2026-12-06-clean-existing-media.md).
//!
//! An item uploaded before the mode keeps its metadata and its real name. R2 cannot rename, and
//! one request cannot copy a large original and all its sizes under the Free plan's CPU and
//! subrequest limits, so the work is split: `stage` writes one cleaned part per call under
//! `media-clean/` (the item is untouched), `commit` points the row at the staged copies and
//! rewrites the old names in one D1 batch, queuing the old keys; `discard` removes copies of
//! a run that did not commit, `trash` deletes the queued old objects.
//! Every order leaves the site serving images: until the batch, rows and posts name the old
//! objects, which exist; after it, the new ones, which were checked to exist first.

use plumblog_auth::json::Value;
use plumblog_auth::{Crypto, base64url};
use plumblog_model::api::{
    ANONYMITY_SETTING, MAX_CLEAN_COMMIT_ITEMS, MAX_CLEAN_COMMIT_OBJECTS, MAX_MEDIA_BODY,
};
use plumblog_model::image_strip::{self, Mode};
use plumblog_model::{Error, ErrorCode, MediaId, Result};
use plumblog_store::{Media, MediaStore, SettingsStore, anonymity};
use worker::HttpMetadata;

use super::media::{bucket, ext_of, invalid, random_stem, release, reserve, sha256_field};
use super::{Input, Principal, changed};
use crate::api::body::{Out, object, quote};
use crate::api::{Ctx, Reply};
use crate::d1::media_clean::{CLEAN_PREFIX, Commit, Item, json_list, path_clash};
use crate::d1::not_found;
use crate::media::{Variant, last_segment, variants};
use crate::test_hooks::{fail_at, pause};
use plumblog_model::media_key::media_key_is_clean;

/// Trash keys one call deletes: one R2 `delete_multiple` (one subrequest), so the bound is
/// D1's parameter size, not the subrequest limit.
const MAX_KEYS: usize = 100;
/// Keys one discard may name: each costs a HEAD (its upload time), so 30 keep the request
/// near 36 subrequests with the principal, under the Free plan's 50.
const MAX_DISCARD: usize = 30;
/// A discard keeps copies younger than this. A commit sees its copies before its batch and
/// again after it (undoing itself when one went), so a discard racing it cannot break the
/// item; this only keeps a run's copies safe while that run is plausibly still going (a
/// commit takes seconds; five minutes leaves room for a slow client between its stages).
const DISCARD_MIN_AGE_MS: u64 = 5 * 60 * 1000;
/// HEADs one trash call may make before deleting: the current files of the items it deletes
/// old keys of. 36 keep it near 42 subrequests with the principal, under the Free plan's 50.
const MAX_TRASH_HEADS: usize = 36;
/// Trash keeps old keys queued less than this ago (ms, the unit of `media_trash.at`). A discard
/// that read the references before a commit's batch may delete that commit's new copies after
/// it; the commit's own HEADs after the batch catch that and undo it, but only while it still
/// runs. Trash HEADs the current files and then deletes the old ones, so if it ran inside that
/// window both could go. Waiting longer than a commit or discard request can live (a D1 query
/// stops at 30 s; each has a few dozen subrequests more) means the discard's delete has landed
/// and the commit has looked again before trash looks, so trash sees a missing file and keeps
/// the old one.
const TRASH_MIN_AGE_MS: i64 = 2 * 60 * 1000;

/// A cleaned key: `media-clean/<22 base64url>/<16 hex>.<ext>`, or for a size
/// `media-clean/<22 base64url>/<16 hex>-<width>-<64 hex>.<ext>`.
#[derive(Debug, PartialEq, Eq)]
struct CleanKey<'a> {
    dir: &'a str,
    stem: &'a str,
    size: Option<(i64, &'a str)>,
    ext: &'a str,
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_stem(s: &str) -> bool {
    is_hex(s, 16)
}

fn parse_key(key: &str) -> Option<CleanKey<'_>> {
    let (dir, name) = key.strip_prefix(CLEAN_PREFIX)?.split_once('/')?;
    let dir_ok = dir.len() == 22
        && dir
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !dir_ok || name.contains('/') {
        return None;
    }
    let (base, ext) = name.rsplit_once('.')?;
    if !["jpg", "png", "webp", "avif", "gif"].contains(&ext) || base.len() < 16 {
        return None;
    }
    let (stem, rest) = base.split_at_checked(16)?;
    if !is_stem(stem) {
        return None;
    }
    let size = if rest.is_empty() {
        None
    } else {
        let (w, sha) = rest.strip_prefix('-')?.split_once('-')?;
        let ok = !w.is_empty()
            && !w.starts_with('0')
            && w.len() <= 5
            && w.bytes().all(|b| b.is_ascii_digit());
        if !ok || !is_hex(sha, 64) {
            return None;
        }
        Some((w.parse().ok()?, sha))
    };
    Some(CleanKey {
        dir,
        stem,
        size,
        ext,
    })
}

/// The row already points only at clean files: the original under `media-clean/` with a random
/// stem, every size under that stem (each part has its own random folder: a size is staged
/// without knowing where its original went); or an upload made while anonymity mode is on
/// (`media/<id>/<16 hex>.<ext>`), whose sizes sit beside it as `<stem>-<width>-<sha>.<ext>`.
fn row_is_clean(m: &Media, sizes: &[Variant]) -> bool {
    if let Some(k) = parse_key(&m.r2_key) {
        return k.size.is_none()
            && sizes.iter().all(|v| {
                parse_key(&v.key)
                    .is_some_and(|s| s.stem == k.stem && s.size.is_some_and(|(w, _)| w == v.width))
            });
    }
    if m.r2_key.starts_with(CLEAN_PREFIX) || !media_key_is_clean(&m.r2_key) {
        return false;
    }
    let Some((base, _)) = m.r2_key.rsplit_once('.') else {
        return false;
    };
    sizes
        .iter()
        .all(|v| v.key.starts_with(&format!("{base}-{}-", v.width)))
}

fn off() -> Error {
    Error::new(
        ErrorCode::MediaAnonymityOff,
        "cleaning existing media works only while anonymity mode is on",
    )
}

fn lost(why: &str) -> Error {
    Error::new(ErrorCode::MediaCleanConflict, why.to_owned())
}

fn failed(what: &str, e: impl std::fmt::Display) -> Error {
    Error::new(ErrorCode::Storage, format!("{what}: {e}"))
}

/// 409 `media.anonymity_off` unless the mode is on (one settings read by primary key).
async fn require_on(ctx: &Ctx) -> Result<()> {
    let on = ctx.store.get_setting(ANONYMITY_SETTING).await?;
    if anonymity::is_on(on.as_deref()) {
        Ok(())
    } else {
        Err(off())
    }
}

fn sizes_of(m: &Media) -> Result<Vec<Variant>> {
    variants(&m.variants_json).map_err(|why| {
        Error::new(
            ErrorCode::Storage,
            format!("media {}: variants_json: {why}", m.id.0),
        )
    })
}

/// Which part a stage call copies.
enum Part {
    Original,
    Size(usize),
}

fn part_of(input: &Input, count: usize) -> Result<Part> {
    match input.value("part") {
        Some(Value::Str(s)) if s == "original" => Ok(Part::Original),
        Some(Value::Int(i)) => usize::try_from(*i)
            .ok()
            .filter(|i| *i < count)
            .map(Part::Size)
            .ok_or_else(|| invalid("part", "not the index of one of the item's sizes")),
        _ => Err(invalid("part", "\"original\" or a size index")),
    }
}

/// Tries [`new_stem`] makes before it gives up. A clash needs an old name that is all hex and
/// the start of the stem (or that starts with it): one in 16 for a one-character name, so 8
/// tries all clashing is about 2^-32 for any real item.
const STEM_TRIES: u32 = 8;

/// Whether `stem` would put an old file name of the item inside one of its new names, or a new
/// name inside an old one (`path_clash`, which the commit refuses): a new name is the stem and
/// then `.` or `-`, and old names are compared whole, so this is the safe side of that test.
fn stem_clashes(m: &Media, sizes: &[Variant], stem: &str) -> bool {
    std::iter::once(m.r2_key.as_str())
        .chain(sizes.iter().map(|v| v.key.as_str()))
        .map(last_segment)
        .any(|old| stem.starts_with(old) || old.starts_with(stem))
}

/// A random stem for the item's original, rolled again while it clashes with an old name
/// (an item named `1` through the API would otherwise get a broken link one time in 16).
async fn new_stem(ctx: &Ctx, m: &Media, sizes: &[Variant]) -> Result<String> {
    for attempt in 0..STEM_TRIES {
        let stem = match crate::test_hooks::stem(ctx, attempt).await {
            Some(s) => s,
            None => random_stem(ctx)?,
        };
        if !stem_clashes(m, sizes, &stem) {
            return Ok(stem);
        }
    }
    worker::console_error!(
        "[{}] media {}: {STEM_TRIES} random stems all clashed with an old file name",
        ctx.request_id.as_str(),
        m.id.0
    );
    Err(Error::new(
        ErrorCode::Internal,
        format!(
            "media {}: no stem found that keeps the old file names apart from the new ones",
            m.id.0
        ),
    ))
}

/// `POST /api/v1/media/{id}/clean/stage`: one part, stripped of every metadata block, put at a
/// new key (a size with R2's SHA-256 check). Cost: 2 D1 reads, 1 R2 get, 1 R2 put, one strip
/// pass, and for a size one SHA-256 of the copy (never of the original).
pub async fn stage(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    require_on(ctx).await?;
    let m = ctx.store.get_media(MediaId(input.id())).await?;
    let sizes = sizes_of(&m)?;
    let part = part_of(input, sizes.len())?;
    let (src, mime, stem, width) = match part {
        Part::Original => (
            m.r2_key.clone(),
            m.mime.clone(),
            new_stem(ctx, &m, &sizes).await?,
            None,
        ),
        Part::Size(i) => {
            let stem = input.str("stem").filter(|s| is_stem(s)).ok_or_else(|| {
                invalid("stem", "the 16 hex characters staging the original gave")
            })?;
            let v = &sizes[i];
            (
                v.key.clone(),
                v.mime.clone(),
                stem.to_owned(),
                Some(v.width),
            )
        }
    };
    let r2 = bucket(ctx)?;
    let rid = ctx.request_id.as_str();
    let obj = r2
        .get(src.clone())
        .execute()
        .await
        .map_err(|e| failed(&format!("R2 get {src}"), e))?
        .ok_or_else(|| {
            worker::console_error!("[{rid}] media {}: R2 object {src} is missing", m.id.0);
            Error::new(
                ErrorCode::NotFound,
                format!("media {} has no R2 object {src}", m.id.0),
            )
        })?;
    let cap = u64::try_from(MAX_MEDIA_BODY).unwrap_or(u64::MAX);
    if obj.size() > cap {
        return Err(failed(
            &format!("R2 object {src}"),
            format!("{} bytes > {cap}", obj.size()),
        ));
    }
    let body = obj
        .body()
        .ok_or_else(|| failed(&format!("R2 object {src}"), "no body"))?
        .bytes()
        .await
        .map_err(|e| failed(&format!("R2 body {src}"), e))?;
    let stripped = image_strip::strip_with(&mime, &body, Mode::All).map_err(|why| {
        let image_strip::Unreadable(why) = why;
        worker::console_warn!("[{rid}] media {} clean refused ({mime}): {why}", m.id.0);
        invalid("part", "the image metadata could not be read")
    })?;
    if let Some(note) = &stripped.note {
        worker::console_warn!("[{rid}] media {} clean ({mime}): {note}", m.id.0);
    }
    if stripped.bytes.is_none() && row_is_clean(&m, &sizes) {
        return Ok(Reply::json(200, staged(None)));
    }
    let cleaned = stripped.bytes.unwrap_or(body);
    // Only a size is hashed: its key and `variants_json` carry the hash, and a size is small.
    // The original can be 20 MiB, whose SHA-256 alone would pass the Free plan's 10 ms CPU, so
    // it is put unhashed and the commit checks it by the etag R2 computed for it.
    let sum = match width {
        Some(_) => Some(ctx.crypto.sha256(&cleaned).await?),
        None => None,
    };
    let hex = sum.map(|s| base64url::hex(&s));
    let mut random = [0u8; 16];
    ctx.crypto.random_bytes(&mut random)?;
    let dir = base64url::encode(&random);
    let ext = ext_of(&mime);
    let key = match (width, &hex) {
        (Some(w), Some(hex)) => format!("{CLEAN_PREFIX}{dir}/{stem}-{w}-{hex}.{ext}"),
        _ => format!("{CLEAN_PREFIX}{dir}/{stem}.{ext}"),
    };
    let bytes = i64::try_from(cleaned.len()).unwrap_or(i64::MAX);
    // A staged copy is stored bytes like an upload: it counts against the daily cap the same
    // way (refused with `media.daily_quota` before anything is written).
    let day = reserve(ctx, p, bytes).await?;
    let etag = match put_copy(&r2, &key, cleaned, &mime, sum).await {
        Ok(etag) => etag,
        Err(e) => {
            release(&ctx.store, rid, day, bytes).await;
            return Err(e);
        }
    };
    pause(ctx, "clean:staged").await;
    fail_at(ctx, "clean:staged", ErrorCode::Storage).await?;
    Ok(Reply::json(
        200,
        staged(Some(&StagedOut {
            key: &key,
            bytes,
            sha256: hex.as_deref(),
            etag: &etag,
            stem: &stem,
        })),
    ))
}

/// Puts one cleaned copy (a size with R2's SHA-256 check); the etag R2 gives it.
async fn put_copy(
    r2: &worker::Bucket,
    key: &str,
    body: Vec<u8>,
    mime: &str,
    sum: Option<[u8; 32]>,
) -> Result<String> {
    let mut put = r2.put(key.to_owned(), body).http_metadata(HttpMetadata {
        content_type: Some(mime.to_owned()),
        ..HttpMetadata::default()
    });
    if let Some(sum) = sum {
        put = put.sha256(sum.to_vec());
    }
    match put.execute().await {
        Ok(Some(o)) => Ok(o.etag()),
        Ok(None) => Err(failed(&format!("R2 put {key}"), "no object returned")),
        Err(e) => Err(failed(&format!("R2 put {key}"), e)),
    }
}

/// What a stage call answers for the copy it wrote.
struct StagedOut<'a> {
    key: &'a str,
    bytes: i64,
    /// A size's SHA-256 (in its key); `None` for the original, which is not hashed.
    sha256: Option<&'a str>,
    etag: &'a str,
    stem: &'a str,
}

fn staged(part: Option<&StagedOut<'_>>) -> String {
    let opt = |v: Option<Out>| v.unwrap_or(Out::Null);
    let p = part;
    object(&[
        ("clean", Out::Bool(part.is_none())),
        ("key", opt(p.map(|p| Out::Str(p.key.to_owned())))),
        ("bytes", opt(p.map(|p| Out::Int(p.bytes)))),
        (
            "sha256",
            opt(p.and_then(|p| p.sha256).map(|s| Out::Str(s.to_owned()))),
        ),
        ("etag", opt(p.map(|p| Out::Str(p.etag.to_owned())))),
        ("stem", opt(p.map(|p| Out::Str(p.stem.to_owned())))),
    ])
}

/// One staged part as the commit body names it. `check` is a size's SHA-256 (64 hex, also in
/// its key) or the original's R2 etag (the original is never hashed in the Worker).
#[derive(Debug, PartialEq, Eq)]
struct Staged {
    key: String,
    bytes: i64,
    check: String,
}

/// How a staged part is identified: a size by its SHA-256, the original by its etag.
#[derive(Clone, Copy)]
enum Check {
    Sha256,
    Etag,
}

/// An R2 etag as the stage answered it: the MD5 in hex, or `<hex>-<parts>` for a multipart one.
fn is_etag(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
}

fn field<'a>(fields: &'a [(String, Value)], name: &str) -> Option<&'a Value> {
    fields.iter().find(|(k, _)| k == name).map(|(_, v)| v)
}

fn staged_of(v: &Value, at: &str, want: Check) -> Result<(Option<i64>, Staged)> {
    let bad = |why: &str| invalid(at, why);
    let Value::Obj(f) = v else {
        return Err(bad(match want {
            Check::Sha256 => "an object with key, bytes and sha256",
            Check::Etag => "an object with key, bytes and etag",
        }));
    };
    let key = match field(f, "key") {
        Some(Value::Str(s)) => s.clone(),
        _ => return Err(bad("key: a string")),
    };
    let bytes = match field(f, "bytes") {
        Some(Value::Int(n)) if *n > 0 => *n,
        _ => return Err(bad("bytes: a positive integer")),
    };
    let check = match want {
        Check::Sha256 => match field(f, "sha256") {
            Some(Value::Str(s)) if is_hex(s, 64) => s.clone(),
            _ => return Err(bad("sha256: 64 lowercase hex characters")),
        },
        Check::Etag => match field(f, "etag") {
            Some(Value::Str(s)) if is_etag(s) => s.clone(),
            _ => return Err(bad("etag: the etag the stage answered")),
        },
    };
    let index = match field(f, "index") {
        Some(Value::Int(n)) => Some(*n),
        None => None,
        _ => return Err(bad("index: an integer")),
    };
    Ok((index, Staged { key, bytes, check }))
}

/// The commit body checked against the row: keys of this stem under `media-clean/`, one per
/// size in the row's order, each size's width and hash in its key.
fn checked_parts(
    m: &Media,
    sizes: &[Variant],
    stem: &str,
    original: &Value,
    list: &Value,
) -> Result<(Staged, Vec<Staged>)> {
    let (_, orig) = staged_of(original, "original", Check::Etag)?;
    if !parse_key(&orig.key)
        .is_some_and(|k| k.size.is_none() && k.stem == stem && k.ext == ext_of(&m.mime))
    {
        return Err(invalid(
            "original",
            "key: not a staged original of this stem and type",
        ));
    }
    let Value::Arr(items) = list else {
        return Err(invalid("variants", "an array"));
    };
    if items.len() != sizes.len() {
        return Err(invalid("variants", "one entry per size of the item"));
    }
    let mut out = Vec::new();
    for (i, (item, v)) in items.iter().zip(sizes).enumerate() {
        let (index, s) = staged_of(item, "variants", Check::Sha256)?;
        if index != i64::try_from(i).ok() {
            return Err(invalid(
                "variants",
                "entries in the item's order, with their index",
            ));
        }
        let ok = parse_key(&s.key).is_some_and(|p| {
            p.stem == stem
                && p.ext == ext_of(&v.mime)
                && p.size == Some((v.width, s.check.as_str()))
        });
        if !ok {
            return Err(invalid(
                "variants",
                "key: not a staged copy of this size and stem",
            ));
        }
        out.push(s);
    }
    Ok((orig, out))
}

/// `variants_json` with each size's key, bytes and hash replaced, the rest as stored.
fn new_sizes_json(sizes: &[Variant], parts: &[Staged]) -> String {
    let items: Vec<String> = sizes
        .iter()
        .zip(parts)
        .map(|(v, s)| {
            object(&[
                ("key", Out::Str(s.key.clone())),
                ("width", Out::Int(v.width)),
                ("height", Out::Int(v.height)),
                ("bytes", Out::Int(s.bytes)),
                ("mime", Out::Str(v.mime.clone())),
                ("sha256", Out::Str(s.check.clone())),
            ])
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// Each staged copy exists with the size the body names, a size with the SHA-256 R2 holds for
/// it and the original with its etag (no re-hash).
async fn check_staged(r2: &worker::Bucket, orig: &Staged, parts: &[Staged]) -> Result<()> {
    for (s, field) in
        std::iter::once((orig, "original")).chain(parts.iter().map(|s| (s, "variants")))
    {
        let head = r2
            .head(s.key.clone())
            .await
            .map_err(|e| failed(&format!("R2 head {}", s.key), e))?
            .ok_or_else(|| invalid(field, "no staged copy at this key"))?;
        if u64::try_from(s.bytes).ok() != Some(head.size()) {
            return Err(invalid(field, "bytes: not the size of the staged copy"));
        }
        if field == "original" {
            if head.etag() != s.check {
                return Err(invalid(
                    field,
                    "etag: not the etag R2 holds for the staged copy",
                ));
            }
            continue;
        }
        let sum = sha256_field(&s.check)?.1;
        if head.checksum().sha256.as_deref() != Some(sum.as_slice()) {
            return Err(invalid(
                field,
                "sha256: not the checksum R2 holds for the staged copy",
            ));
        }
    }
    Ok(())
}

/// The error of one item of a commit: carries its id as `media_id`, so a client of a batch
/// knows which item to look at (nothing in the batch changed).
fn of_item(id: i64) -> impl Fn(Error) -> Error {
    move |e| e.with_number("media_id", id)
}

fn too_many(items: usize, objects: usize) -> Error {
    let n = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
    Error::new(
        ErrorCode::MediaCleanTooMany,
        format!(
            "a commit names at most {MAX_CLEAN_COMMIT_ITEMS} items and \
             {MAX_CLEAN_COMMIT_OBJECTS} staged files (originals and sizes, over all items); this \
             one names {items} items and {objects} files: send the items in smaller commits"
        ),
    )
    .with_number("limit_items", n(MAX_CLEAN_COMMIT_ITEMS))
    .with_number("items", n(items))
    .with_number("limit_objects", n(MAX_CLEAN_COMMIT_OBJECTS))
    .with_number("objects", n(objects))
}

/// One item of a commit body, its shape checked; checked against its row later.
struct BodyItem<'a> {
    id: i64,
    stem: &'a str,
    original: &'a Value,
    variants: &'a Value,
}

/// The body's `items`: each once, each with its own stem, at most [`MAX_CLEAN_COMMIT_ITEMS`]
/// of them and [`MAX_CLEAN_COMMIT_OBJECTS`] files in all (counted from the body, before any read).
fn items_of(input: &Input) -> Result<Vec<BodyItem<'_>>> {
    let list = match input.value("items") {
        Some(Value::Arr(list)) if !list.is_empty() => list,
        _ => return Err(invalid("items", "a non-empty array of items")),
    };
    let files = |v: &Value| match v {
        Value::Obj(f) => match field(f, "variants") {
            Some(Value::Arr(v)) => 1 + v.len(),
            _ => 1,
        },
        _ => 1,
    };
    if list.len() > MAX_CLEAN_COMMIT_ITEMS {
        return Err(too_many(list.len(), list.iter().map(files).sum()));
    }
    let mut out: Vec<BodyItem<'_>> = Vec::new();
    for v in list {
        let Value::Obj(f) = v else {
            return Err(invalid(
                "items",
                "each an object with id, stem, original and variants",
            ));
        };
        let id = match field(f, "id") {
            Some(Value::Int(n)) if *n > 0 => *n,
            _ => return Err(invalid("items", "id: a media id")),
        };
        let at = of_item(id);
        let stem = match field(f, "stem") {
            Some(Value::Str(s)) if is_stem(s) => s.as_str(),
            _ => return Err(at(invalid("stem", "16 hex characters"))),
        };
        let (Some(original), Some(variants)) = (field(f, "original"), field(f, "variants")) else {
            return Err(at(invalid(
                "original",
                "original and variants are required",
            )));
        };
        if out.iter().any(|b| b.id == id) {
            return Err(at(invalid("items", "each item once")));
        }
        // Every staged key carries its stem, so distinct stems keep the items' keys apart.
        if out.iter().any(|b| b.stem == stem) {
            return Err(at(invalid("stem", "each item its own stem")));
        }
        out.push(BodyItem {
            id,
            stem,
            original,
            variants,
        });
    }
    let objects: usize = out
        .iter()
        .map(|b| {
            1 + if let Value::Arr(v) = b.variants {
                v.len()
            } else {
                0
            }
        })
        .sum();
    if objects > MAX_CLEAN_COMMIT_OBJECTS {
        return Err(too_many(out.len(), objects));
    }
    Ok(out)
}

async fn undo_if_gone(
    ctx: &Ctx,
    r2: &worker::Bucket,
    c: &Commit<'_>,
    new_keys: &[(i64, String)],
) -> Result<()> {
    // The copies were seen before the batch, but a discard may have deleted them since (they
    // were no row's yet). Seen again before any old object goes: if one is missing the whole
    // batch is undone, so every item goes back to its old objects, which still exist.
    let rid = ctx.request_id.as_str();
    let mut missing = Vec::new();
    for (id, key) in new_keys {
        match r2.head(key.clone()).await {
            Ok(Some(_)) => {}
            Ok(None) => missing.push((*id, key.clone())),
            Err(e) => missing.push((*id, format!("{key} ({e})"))),
        }
    }
    let Some(&(first, _)) = missing.first() else {
        return Ok(());
    };
    let named: Vec<String> = missing
        .iter()
        .map(|(id, k)| format!("media {id}: {k}"))
        .collect();
    worker::console_error!(
        "[{rid}] media clean: staged copies gone after the commit, undoing it: {}",
        named.join(", ")
    );
    let at = of_item(first);
    Err(match ctx.store.undo_media_clean(c).await {
        Ok(true) => at(lost(
            "a staged copy was deleted while the commit ran; nothing changed: stage again",
        )),
        Ok(false) => at(failed(
            &format!(
                "staged copies {} are gone and the undo found the items changed (old keys: {})",
                named.join(", "),
                old_keys(c).join(", ")
            ),
            "not undone",
        )),
        Err(e) => at(failed(
            &format!(
                "staged copies {} are gone and undoing the commit failed (old keys: {})",
                named.join(", "),
                old_keys(c).join(", ")
            ),
            e,
        )),
    })
}

fn old_keys(c: &Commit<'_>) -> Vec<String> {
    c.items.iter().flat_map(|it| it.trash.clone()).collect()
}

/// An item of a commit, checked against its row and not already on its copies.
struct Planned<'a> {
    m: &'a Media,
    run: Option<String>,
    sizes: Vec<Variant>,
    orig: Staged,
    parts: Vec<Staged>,
}

/// `POST /api/v1/media/clean/commit`: one or more items, all or nothing, in one D1 batch whose
/// rewrites scan each table once for the whole batch. Deletes nothing: the old keys go into
/// `media_trash` and the trash route deletes them (after checking every file the rows now name
/// exists). Cost: 3 D1 reads (the mode, the rows, the in-use keys), one HEAD per staged file
/// before the batch and one after (at most [`MAX_CLEAN_COMMIT_OBJECTS`] each), one D1 batch and
/// the log entry, an undo batch if a copy went: at most 42 subrequests of its own, about 46
/// with the principal and the write counter (the Free plan allows 50).
pub async fn commit(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    require_on(ctx).await?;
    let body = items_of(input)?;
    let ids: Vec<i64> = body.iter().map(|b| b.id).collect();
    let rows = ctx.store.media_for_clean(&ids).await?;
    let mut plans = Vec::new();
    for b in &body {
        let at = of_item(b.id);
        let (m, run) = rows
            .iter()
            .find(|(m, _)| m.id.0 == b.id)
            .ok_or_else(|| at(not_found("media", b.id)))?;
        let sizes = sizes_of(m).map_err(&at)?;
        let (orig, parts) =
            checked_parts(m, &sizes, b.stem, b.original, b.variants).map_err(&at)?;
        // The same commit sent again after its answer was lost: the row already holds exactly
        // these copies, so the item is skipped instead of a 409. Its old keys were queued by
        // the first send (none listed here); the trash route deletes them.
        if m.r2_key == orig.key && sizes.iter().zip(&parts).all(|(v, s)| v.key == s.key) {
            continue;
        }
        plans.push(Planned {
            m,
            run: run.clone(),
            sizes,
            orig,
            parts,
        });
    }
    if plans.is_empty() {
        return Ok(Reply::json(
            200,
            object(&[("old_keys_left", keys_json(&[]))]),
        ));
    }
    let new_keys: Vec<(i64, String)> = plans
        .iter()
        .flat_map(|pl| {
            std::iter::once(&pl.orig)
                .chain(&pl.parts)
                .map(|s| (pl.m.id.0, s.key.clone()))
        })
        .collect();
    let items: Vec<Item> = plans.iter().map(item_of).collect();
    // Checked before any subrequest: such a batch would rewrite a link twice (stage re-rolls a
    // stem that would clash, so only a hand-made body gets here).
    if let Some(id) = path_clash(&items) {
        return Err(of_item(id)(invalid(
            "stem",
            "an old file name of the item is part of a new one (or the other way round): stage \
             the original again for a new stem",
        )));
    }
    let keys: Vec<String> = new_keys.iter().map(|(_, k)| k.clone()).collect();
    if let Some(used) = ctx.store.media_keys_in_use(&keys).await?.first() {
        let id = new_keys
            .iter()
            .find(|(_, k)| k == used)
            .map_or(0, |(id, _)| *id);
        return Err(of_item(id)(lost("a staged key is already used by an item")));
    }
    let r2 = bucket(ctx)?;
    for pl in &plans {
        check_staged(&r2, &pl.orig, &pl.parts)
            .await
            .map_err(of_item(pl.m.id.0))?;
    }
    pause(ctx, "clean:before_batch").await;
    fail_at(ctx, "clean:before_batch", ErrorCode::Storage).await?;
    let mut nonce = [0u8; 16];
    ctx.crypto.random_bytes(&mut nonce)?;
    let run = base64url::hex(&nonce);
    let c = Commit {
        run: &run,
        items: &items,
        now: ctx.now,
    };
    if let Some(id) = ctx.store.commit_media_clean(&c).await?.first() {
        return Err(of_item(*id)(lost(
            "the item changed since its parts were staged; nothing in this commit changed",
        )));
    }
    let subject: Vec<String> = items.iter().map(|it| it.id.to_string()).collect();
    changed(ctx, p, "media.clean", &subject.join(",")).await;
    pause(ctx, "clean:after_batch").await;
    fail_at(ctx, "clean:after_batch", ErrorCode::Storage).await?;
    undo_if_gone(ctx, &r2, &c, &new_keys).await?;
    Ok(Reply::json(
        200,
        object(&[("old_keys_left", keys_json(&old_keys(&c)))]),
    ))
}

/// The batch item of a planned one: each old file name with its new one, the old keys to
/// queue, the row's state before and after.
fn item_of(pl: &Planned<'_>) -> Item {
    let m = pl.m;
    let mut names = vec![(
        last_segment(&m.r2_key).to_owned(),
        last_segment(&pl.orig.key).to_owned(),
    )];
    names.extend(pl.sizes.iter().zip(&pl.parts).map(|(v, s)| {
        (
            last_segment(&v.key).to_owned(),
            last_segment(&s.key).to_owned(),
        )
    }));
    let mut trash = vec![m.r2_key.clone()];
    trash.extend(pl.sizes.iter().map(|v| v.key.clone()));
    Item {
        id: m.id.0,
        old_key: m.r2_key.clone(),
        old_variants_json: m.variants_json.clone(),
        old_bytes: m.bytes,
        old_sha256: m.sha256.clone(),
        old_run: pl.run.clone(),
        new_key: pl.orig.key.clone(),
        bytes: pl.orig.bytes,
        variants_json: new_sizes_json(&pl.sizes, &pl.parts),
        names,
        trash,
    }
}

fn keys_json(keys: &[String]) -> Out {
    Out::Raw(json_list(keys))
}

fn keys_of(input: &Input) -> Result<Vec<String>> {
    let keys = input
        .strs("keys")
        .ok_or_else(|| invalid("keys", "an array of strings"))?;
    if keys.len() > MAX_DISCARD {
        return Err(invalid("keys", "at most 30"));
    }
    if keys.iter().any(|k| parse_key(k).is_none()) {
        return Err(invalid("keys", "only staged copies under media-clean/"));
    }
    Ok(keys.into_iter().map(str::to_owned).collect())
}

/// The minimum age a discard asks of a copy; a test build may lower it
/// (`PLUMBLOG_TEST_DISCARD_AGE_MS`, same locks as the other test hooks).
fn discard_min_age(ctx: &Ctx) -> u64 {
    #[cfg(feature = "contract-tests")]
    if ctx
        .env
        .var("PLUMBLOG_CONTRACT_TESTS")
        .is_ok_and(|v| v.to_string() == "wipe-db")
        && let Ok(v) = ctx.env.var("PLUMBLOG_TEST_DISCARD_AGE_MS")
        && let Ok(ms) = v.to_string().parse()
    {
        return ms;
    }
    let _ = ctx;
    DISCARD_MIN_AGE_MS
}

/// `POST /api/v1/media/clean/discard`. Cost: 3 D1 reads, one HEAD per key (at most 30), one R2
/// `delete_multiple`.
pub async fn discard(ctx: &Ctx, input: &Input) -> Result<Reply> {
    require_on(ctx).await?;
    let keys = keys_of(input)?;
    let r2 = bucket(ctx)?;
    let now = u64::try_from(ctx.now).unwrap_or_default();
    let min_age = discard_min_age(ctx);
    let mut old = Vec::new();
    let mut young = Vec::new();
    for key in keys {
        match r2.head(key.clone()).await {
            Ok(Some(o)) if now.saturating_sub(o.uploaded().as_millis()) < min_age => {
                young.push(key);
            }
            // Gone already counts as deleted, so a retry is idempotent.
            Ok(_) => old.push(key),
            Err(e) => return Err(failed(&format!("R2 head {key}"), e)),
        }
    }
    pause(ctx, "clean:discard_headed").await;
    // References are read last, right before the delete, so a commit that landed while the
    // HEADs ran (its row now names the copies) keeps them. A key is kept when a row names it,
    // or names its stem: every copy of a run whose commit landed stays with that run.
    let mut in_use = ctx.store.media_keys_in_use(&old).await?;
    let stems: Vec<String> = old
        .iter()
        .filter_map(|k| parse_key(k).map(|p| p.stem.to_owned()))
        .collect();
    let used_stems = ctx.store.media_stems_in_use(&stems).await?;
    for key in &old {
        let by_stem = parse_key(key).is_some_and(|p| used_stems.iter().any(|s| s == p.stem));
        if by_stem && !in_use.contains(key) {
            in_use.push(key.clone());
        }
    }
    let free: Vec<String> = old.into_iter().filter(|k| !in_use.contains(k)).collect();
    young.retain(|k| !in_use.contains(k));
    let (deleted, failed_keys) = delete_all(ctx, &free).await?;
    Ok(Reply::json(
        200,
        object(&[
            ("deleted", keys_json(&deleted)),
            ("in_use", keys_json(&in_use)),
            ("young", keys_json(&young)),
            ("failed", keys_json(&failed_keys)),
        ]),
    ))
}

/// `GET /api/v1/media/clean/status`. Cost: one settings read and one D1 query over `media` and
/// `media_trash`; with `cost=true` it also reads every table a commit scans (about one commit's
/// rows read), so a settings screen asks without it.
pub async fn status(ctx: &Ctx, input: &Input) -> Result<Reply> {
    require_on(ctx).await?;
    let cost = input.bool("cost").unwrap_or(false);
    let s = ctx.store.media_clean_status(cost).await?;
    Ok(Reply::json(
        200,
        object(&[
            ("left", Out::Int(s.left)),
            ("objects_left", Out::Int(s.objects_left)),
            (
                "rows_per_batch",
                s.rows_per_batch.map_or(Out::Null, Out::Int),
            ),
            ("trash_queued", Out::Int(s.trash_queued)),
        ]),
    ))
}

/// Deletes `keys` in one R2 call: (deleted, failed).
async fn delete_all(ctx: &Ctx, keys: &[String]) -> Result<(Vec<String>, Vec<String>)> {
    if keys.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    match bucket(ctx)?.delete_multiple(keys.to_vec()).await {
        Ok(()) => Ok((keys.to_vec(), Vec::new())),
        Err(e) => {
            worker::console_error!(
                "[{}] media clean: deleting {} left: {e}",
                ctx.request_id.as_str(),
                keys.iter().map(|k| quote(k)).collect::<Vec<_>>().join(", ")
            );
            Ok((Vec::new(), keys.to_vec()))
        }
    }
}

/// The keys an item uses now (its original and every size), from its row's columns.
fn live_keys(id: i64, r2_key: &str, variants_json: &str) -> Result<Vec<String>> {
    let sizes = variants(variants_json).map_err(|why| {
        Error::new(
            ErrorCode::Storage,
            format!("media {id}: variants_json: {why}"),
        )
    })?;
    let mut keys = vec![r2_key.to_owned()];
    keys.extend(sizes.into_iter().map(|v| v.key));
    Ok(keys)
}

/// `POST /api/v1/media/clean/trash`: deletes old keys commits queued, a few items per call.
/// Before deleting anything it HEADs every key each of those items uses now; one missing (a
/// commit whose copies went and whose undo did not run yet, or any other loss) deletes nothing:
/// 409 `media.clean_missing`, logged with the item and the key, since the old file may be the
/// only copy left. Keys queued less than [`TRASH_MIN_AGE_MS`] ago are kept and listed as
/// `young`. Cost: 2 D1 reads, at most 36 HEADs, one R2 `delete_multiple`, one D1 delete.
pub async fn trash(ctx: &Ctx) -> Result<Reply> {
    require_on(ctx).await?;
    let limit = i64::try_from(MAX_KEYS).unwrap_or(100);
    let all = ctx
        .store
        .media_trash(limit + 1, ctx.now - TRASH_MIN_AGE_MS)
        .await?;
    // Young rows come last, so the ones to delete now are the first.
    let (young, rows): (Vec<_>, Vec<_>) = all.into_iter().partition(|r| r.young);
    let young: Vec<String> = young.into_iter().map(|r| r.key).collect();
    let mut more = rows.len() > MAX_KEYS;
    // Whole items only, in order, while their HEADs fit the budget (the first always fits:
    // an original and at most 8 sizes).
    let (mut keys, mut checks): (Vec<String>, Vec<(i64, String)>) = (Vec::new(), Vec::new());
    let mut heads = 0;
    let mut item: Option<i64> = None;
    for r in rows.iter().take(MAX_KEYS) {
        if item != Some(r.media_id) {
            let live = match &r.live {
                Some((key, sizes)) => live_keys(r.media_id, key, sizes)?,
                None => Vec::new(),
            };
            if item.is_some() && heads + live.len() > MAX_TRASH_HEADS {
                more = true;
                break;
            }
            heads += live.len();
            checks.extend(live.into_iter().map(|k| (r.media_id, k)));
            item = Some(r.media_id);
        }
        keys.push(r.key.clone());
    }
    let r2 = bucket(ctx)?;
    let rid = ctx.request_id.as_str();
    let mut missing = Vec::new();
    for (id, key) in &checks {
        match r2.head(key.clone()).await {
            Ok(Some(_)) => {}
            Ok(None) => missing.push(format!("media {id}: {key}")),
            Err(e) => missing.push(format!("media {id}: {key} ({e})")),
        }
    }
    if !missing.is_empty() {
        worker::console_error!(
            "[{rid}] media clean trash: deleted nothing, files in use are missing: {}",
            missing.join(", ")
        );
        return Err(Error::new(
            ErrorCode::MediaCleanMissing,
            format!(
                "files in use are missing, so no old file was deleted: {}",
                missing.join(", ")
            ),
        ));
    }
    let (deleted, failed_keys) = delete_all(ctx, &keys).await?;
    ctx.store.media_untrash(&deleted).await?;
    Ok(Reply::json(
        200,
        object(&[
            ("deleted", keys_json(&deleted)),
            ("failed", keys_json(&failed_keys)),
            ("more", Out::Bool(more)),
            ("young", keys_json(&young)),
        ]),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = "AAAAAAAAAAAAAAAAAAAAAA";
    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const ETAG: &str = "0123456789abcdef0123456789abcdef";

    fn media(key: &str, sizes: &str) -> Media {
        Media {
            id: MediaId(7),
            r2_key: key.into(),
            mime: "image/jpeg".into(),
            bytes: 1,
            width: 64,
            height: 48,
            alt: String::new(),
            variants_json: sizes.into(),
            uploaded_by: None,
            created_at: 0,
            sha256: None,
        }
    }

    #[test]
    fn a_stem_clashes_with_an_old_name_it_starts_with_or_that_starts_it() {
        let size = |key: &str| Variant {
            key: key.into(),
            width: 480,
            height: 360,
            bytes: Some(1),
            mime: "image/webp".into(),
            sha256: String::new(),
        };
        let m = media("media/r/1", "[]");
        let sizes = [size("media/r/ab-480.webp")];
        assert!(stem_clashes(&m, &sizes, "1f3a5c7e9b0d2f4a"), "the original");
        assert!(stem_clashes(
            &m,
            &[size("media/r/1f3a")],
            "1f3a5c7e9b0d2f4a"
        ));
        assert!(stem_clashes(
            &media("media/r/1f3a5c7e9b0d2f4a.jpg", "[]"),
            &[],
            "1f3a5c7e9b0d2f4a"
        ));
        assert!(!stem_clashes(&m, &sizes, "f13a5c7e9b0d2f4a"));
        assert!(!stem_clashes(
            &media("media/r/heron.jpg", "[]"),
            &sizes,
            "abcdef0123456789"
        ));
    }

    #[test]
    fn keys_parse_only_in_the_clean_shape() {
        let orig = format!("media-clean/{DIR}/0123456789abcdef.jpg");
        assert_eq!(
            parse_key(&orig),
            Some(CleanKey {
                dir: DIR,
                stem: "0123456789abcdef",
                size: None,
                ext: "jpg"
            })
        );
        let size = format!("media-clean/{DIR}/0123456789abcdef-480-{SHA}.avif");
        assert_eq!(parse_key(&size).and_then(|k| k.size), Some((480, SHA)));
        for bad in [
            format!("media/{DIR}/0123456789abcdef.jpg"),
            format!("media-clean/{DIR}/0123456789ABCDEF.jpg"),
            format!("media-clean/{DIR}/0123456789abcde.jpg"),
            format!("media-clean/{DIR}/0123456789abcdefx.jpg"),
            format!("media-clean/{DIR}/0123456789abcdef.svg"),
            format!("media-clean/{DIR}/x/0123456789abcdef.jpg"),
            format!("media-clean/{DIR}/0123456789abcdef-0480-{SHA}.avif"),
            format!("media-clean/{DIR}/0123456789abcdef-480-{}.avif", &SHA[1..]),
            "media-clean/AAAA/0123456789abcdef.jpg".to_owned(),
            format!("media-clean/{}/0123456789abcdef.jpg", "A".repeat(21) + "."),
            "media-clean/".to_owned(),
            String::new(),
        ] {
            assert_eq!(parse_key(&bad), None, "{bad}");
        }
    }

    #[test]
    fn a_row_is_clean_only_when_every_key_is_of_one_run() {
        let orig = format!("media-clean/{DIR}/0123456789abcdef.jpg");
        let size = format!("media-clean/{DIR}/0123456789abcdef-480-{SHA}.avif");
        let list = format!("[{{\"key\":\"{size}\",\"mime\":\"image/avif\",\"width\":480}}]");
        let m = media(&orig, &list);
        assert!(row_is_clean(&m, &variants(&list).unwrap()));
        assert!(row_is_clean(&media(&orig, "[]"), &[]));
        let other = format!("media-clean/{DIR}/fedcba9876543210-480-{SHA}.avif");
        let list = format!("[{{\"key\":\"{other}\",\"mime\":\"image/avif\",\"width\":480}}]");
        assert!(!row_is_clean(
            &media(&orig, &list),
            &variants(&list).unwrap()
        ));
        let old = "[{\"key\":\"media/r/heron-480-aa.avif\",\"mime\":\"image/avif\",\"width\":480}]";
        assert!(!row_is_clean(&media(&orig, old), &variants(old).unwrap()));
        // An upload made while the mode is on: clean, sizes beside it included.
        let up = "media/r/0123456789abcdef.jpg";
        assert!(row_is_clean(&media(up, "[]"), &[]));
        let usize_ = format!("media/r/0123456789abcdef-480-{SHA}.avif");
        let list = format!("[{{\"key\":\"{usize_}\",\"mime\":\"image/avif\",\"width\":480}}]");
        assert!(row_is_clean(&media(up, &list), &variants(&list).unwrap()));
        // A size that is not the original's, or an old name, is not.
        assert!(!row_is_clean(&media(up, old), &variants(old).unwrap()));
        assert!(!row_is_clean(&media("media/r/heron.jpg", "[]"), &[]));
        assert!(!row_is_clean(&media("media-clean/x/heron.jpg", "[]"), &[]));
    }

    fn obj(key: &str, index: Option<i64>) -> Value {
        let mut f = vec![
            ("key".to_owned(), Value::Str(key.to_owned())),
            ("bytes".to_owned(), Value::Int(5)),
            ("sha256".to_owned(), Value::Str(SHA.to_owned())),
            ("etag".to_owned(), Value::Str(ETAG.to_owned())),
        ];
        if let Some(i) = index {
            f.push(("index".to_owned(), Value::Int(i)));
        }
        Value::Obj(f)
    }

    /// CPU of staging the largest original an upload allows (20 MiB JPEG with EXIF), for
    /// `scripts/perf`: the strip pass only. The original is not hashed (R2's etag identifies it;
    /// a pure-Rust SHA-256 of these bytes took about 81 ms natively); R2 get and put are I/O and
    /// not here. Free plan: 10 ms CPU a request.
    #[test]
    fn clean_stage_perf_largest_original() {
        let photo = include_bytes!("../../../../../tools/worker-test/fixtures/gps/photo.jpg");
        let pad = MAX_MEDIA_BODY - photo.len();
        let mut big = photo[..photo.len() - 2].to_vec();
        big.extend(std::iter::repeat_n(0u8, pad));
        big.extend_from_slice(&photo[photo.len() - 2..]);
        let time = |f: &dyn Fn()| {
            (0..5)
                .map(|_| {
                    let t = std::time::Instant::now();
                    f();
                    t.elapsed()
                })
                .min()
                .unwrap()
        };
        let strip = time(&|| {
            let out = image_strip::strip_with("image/jpeg", &big, Mode::All).unwrap();
            assert!(out.bytes.is_some(), "the fixture's metadata goes");
        });
        eprintln!(
            "perf clean stage, 20 MiB JPEG original: strip {strip:?} natively, no hash (Free plan: 10ms CPU a request)"
        );
    }

    #[test]
    fn a_commit_body_must_match_the_row() {
        let stem = "0123456789abcdef";
        let list = "[{\"key\":\"media/r/h-480-aa.avif\",\"mime\":\"image/avif\",\"width\":480}]";
        let m = media("media/r/h.jpg", list);
        let sizes = variants(list).unwrap();
        let orig = obj(&format!("media-clean/{DIR}/{stem}.jpg"), None);
        let size = format!("media-clean/{DIR}/{stem}-480-{SHA}.avif");
        let good = Value::Arr(vec![obj(&size, Some(0))]);
        let (o, parts) = checked_parts(&m, &sizes, stem, &orig, &good).unwrap();
        assert_eq!(o.bytes, 5);
        assert_eq!(parts[0].key, size);
        let json = new_sizes_json(&sizes, &parts);
        assert_eq!(
            json,
            format!(
                "[{{\"key\":\"{size}\",\"width\":480,\"height\":0,\"bytes\":5,\"mime\":\"image/avif\",\"sha256\":\"{SHA}\"}}]"
            )
        );
        for (why, o, l) in [
            (
                "other stem",
                obj(&format!("media-clean/{DIR}/fedcba9876543210.jpg"), None),
                good.clone(),
            ),
            (
                "other type",
                obj(&format!("media-clean/{DIR}/{stem}.png"), None),
                good.clone(),
            ),
            ("live key", obj("media/r/h.jpg", None), good.clone()),
            (
                "original without its etag",
                Value::Obj(vec![
                    (
                        "key".to_owned(),
                        Value::Str(format!("media-clean/{DIR}/{stem}.jpg")),
                    ),
                    ("bytes".to_owned(), Value::Int(5)),
                    ("sha256".to_owned(), Value::Str(SHA.to_owned())),
                ]),
                good.clone(),
            ),
            ("missing size", orig.clone(), Value::Arr(vec![])),
            (
                "wrong index",
                orig.clone(),
                Value::Arr(vec![obj(&size, Some(1))]),
            ),
            ("no index", orig.clone(), Value::Arr(vec![obj(&size, None)])),
            (
                "other width",
                orig.clone(),
                Value::Arr(vec![obj(
                    &format!("media-clean/{DIR}/{stem}-960-{SHA}.avif"),
                    Some(0),
                )]),
            ),
            (
                "hash not in key",
                orig.clone(),
                Value::Arr(vec![obj(
                    &format!("media-clean/{DIR}/{stem}-480-{}.avif", "f".repeat(64)),
                    Some(0),
                )]),
            ),
        ] {
            assert!(checked_parts(&m, &sizes, stem, &o, &l).is_err(), "{why}");
        }
    }
}
