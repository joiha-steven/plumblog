//! Cleaning an existing media item for anonymity mode (docs/ARCHITECTURE.md, Anonymity mode,
//! "Cleaning existing media"; docs/decisions/2026-12-06-clean-existing-media.md).
//!
//! An item uploaded before the mode keeps its metadata and its real name. R2 cannot rename, and
//! one request cannot copy a large original and all its sizes under the Free plan's CPU and
//! subrequest limits, so the work is split: `stage` writes one cleaned part per call under
//! `media-clean/` (the item is untouched), `commit` points the row at the staged copies and
//! rewrites the old names in one D1 batch, then deletes the old objects; `discard` removes
//! copies of a run that did not commit, `trash` the old objects a commit could not delete.
//! Every order leaves the site serving images: until the batch, rows and posts name the old
//! objects, which exist; after it, the new ones, which were checked to exist first.

use plumblog_auth::json::Value;
use plumblog_auth::{Crypto, base64url};
use plumblog_model::api::{ANONYMITY_SETTING, MAX_MEDIA_BODY};
use plumblog_model::image_strip::{self, Mode};
use plumblog_model::{Error, ErrorCode, MediaId, Result};
use plumblog_store::{Media, MediaStore, SettingsStore, anonymity};
use worker::HttpMetadata;

use super::media::{bucket, ext_of, invalid, random_stem, release, reserve, sha256_field};
use super::{Input, Principal, changed};
use crate::api::body::{Out, object, quote};
use crate::api::{Ctx, Reply};
use crate::d1::media_clean::{CLEAN_PREFIX, Commit, json_list};
use crate::media::{Variant, last_segment, variants};
use crate::test_hooks::{fail_at, pause};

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
/// Old keys one item can have in the trash: its original and at most 8 sizes, per clean.
const TRASH_PER_ITEM: i64 = 40;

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

/// The row already points only at cleaned copies of one run: the original under
/// `media-clean/` with a random stem, every size under that stem. (Each part has its own random
/// folder: a size is staged without knowing where its original went.)
fn row_is_clean(m: &Media, sizes: &[Variant]) -> bool {
    let Some(k) = parse_key(&m.r2_key) else {
        return false;
    };
    k.size.is_none()
        && sizes.iter().all(|v| {
            parse_key(&v.key)
                .is_some_and(|s| s.stem == k.stem && s.size.is_some_and(|(w, _)| w == v.width))
        })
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

/// `POST /api/v1/media/{id}/clean/stage`: one part, stripped of every metadata block, put at a
/// new key with R2's SHA-256 check. Cost: 2 D1 reads, 1 R2 get, 1 R2 put, one strip pass and
/// one SHA-256 of the part.
pub async fn stage(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    require_on(ctx).await?;
    let m = ctx.store.get_media(MediaId(input.id())).await?;
    let sizes = sizes_of(&m)?;
    let part = part_of(input, sizes.len())?;
    let (src, mime, stem, width) = match part {
        Part::Original => (m.r2_key.clone(), m.mime.clone(), random_stem(ctx)?, None),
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
    let sum = ctx.crypto.sha256(&cleaned).await?;
    let hex = base64url::hex(&sum);
    let mut random = [0u8; 16];
    ctx.crypto.random_bytes(&mut random)?;
    let dir = base64url::encode(&random);
    let ext = ext_of(&mime);
    let key = match width {
        None => format!("{CLEAN_PREFIX}{dir}/{stem}.{ext}"),
        Some(w) => format!("{CLEAN_PREFIX}{dir}/{stem}-{w}-{hex}.{ext}"),
    };
    let bytes = i64::try_from(cleaned.len()).unwrap_or(i64::MAX);
    // A staged copy is stored bytes like an upload: it counts against the daily cap the same
    // way (refused with `media.daily_quota` before anything is written).
    let day = reserve(ctx, p, bytes).await?;
    let put = r2
        .put(key.clone(), cleaned)
        .http_metadata(HttpMetadata {
            content_type: Some(mime.clone()),
            ..HttpMetadata::default()
        })
        .sha256(sum.to_vec())
        .execute()
        .await;
    if let Err(e) = put {
        release(&ctx.store, rid, day, bytes).await;
        return Err(failed(&format!("R2 put {key}"), e));
    }
    pause(ctx, "clean:staged").await;
    fail_at(ctx, "clean:staged", ErrorCode::Storage).await?;
    Ok(Reply::json(200, staged(Some((&key, bytes, &hex, &stem)))))
}

fn staged(part: Option<(&str, i64, &str, &str)>) -> String {
    let opt = |v: Option<Out>| v.unwrap_or(Out::Null);
    object(&[
        ("clean", Out::Bool(part.is_none())),
        ("key", opt(part.map(|p| Out::Str(p.0.to_owned())))),
        ("bytes", opt(part.map(|p| Out::Int(p.1)))),
        ("sha256", opt(part.map(|p| Out::Str(p.2.to_owned())))),
        ("stem", opt(part.map(|p| Out::Str(p.3.to_owned())))),
    ])
}

/// One staged part as the commit body names it.
#[derive(Debug, PartialEq, Eq)]
struct Staged {
    key: String,
    bytes: i64,
    sha256: String,
}

fn field<'a>(fields: &'a [(String, Value)], name: &str) -> Option<&'a Value> {
    fields.iter().find(|(k, _)| k == name).map(|(_, v)| v)
}

fn staged_of(v: &Value, at: &str) -> Result<(Option<i64>, Staged)> {
    let bad = |why: &str| invalid(at, why);
    let Value::Obj(f) = v else {
        return Err(bad("an object with key, bytes and sha256"));
    };
    let key = match field(f, "key") {
        Some(Value::Str(s)) => s.clone(),
        _ => return Err(bad("key: a string")),
    };
    let bytes = match field(f, "bytes") {
        Some(Value::Int(n)) if *n > 0 => *n,
        _ => return Err(bad("bytes: a positive integer")),
    };
    let sha256 = match field(f, "sha256") {
        Some(Value::Str(s)) if is_hex(s, 64) => s.clone(),
        _ => return Err(bad("sha256: 64 lowercase hex characters")),
    };
    let index = match field(f, "index") {
        Some(Value::Int(n)) => Some(*n),
        None => None,
        _ => return Err(bad("index: an integer")),
    };
    Ok((index, Staged { key, bytes, sha256 }))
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
    let (_, orig) = staged_of(original, "original")?;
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
        let (index, s) = staged_of(item, "variants")?;
        if index != i64::try_from(i).ok() {
            return Err(invalid(
                "variants",
                "entries in the item's order, with their index",
            ));
        }
        let ok = parse_key(&s.key).is_some_and(|p| {
            p.stem == stem
                && p.ext == ext_of(&v.mime)
                && p.size == Some((v.width, s.sha256.as_str()))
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
                ("sha256", Out::Str(s.sha256.clone())),
            ])
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// Each staged copy exists with the size and the R2-held SHA-256 the body names (no re-hash).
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
        let sum = sha256_field(&s.sha256)?.1;
        if head.checksum().sha256.as_deref() != Some(sum.as_slice()) {
            return Err(invalid(
                field,
                "sha256: not the checksum R2 holds for the staged copy",
            ));
        }
    }
    Ok(())
}

async fn undo_if_gone(
    ctx: &Ctx,
    r2: &worker::Bucket,
    c: &Commit<'_>,
    new_keys: &[String],
) -> Result<()> {
    // The copies were seen before the batch, but a discard may have deleted them since (they
    // were no row's yet). Seen again before any old object goes: if one is missing the batch
    // is undone, so the item goes back to its old objects, which still exist.
    let rid = ctx.request_id.as_str();
    let mut missing = Vec::new();
    for key in new_keys {
        match r2.head(key.clone()).await {
            Ok(Some(_)) => {}
            Ok(None) => missing.push(key.clone()),
            Err(e) => missing.push(format!("{key} ({e})")),
        }
    }
    if !missing.is_empty() {
        worker::console_error!(
            "[{rid}] media {}: staged copies gone after the commit, undoing it: {}",
            c.id,
            missing.join(", ")
        );
        return Err(match ctx.store.undo_media_clean(c).await {
            Ok(_) => {
                lost("a staged copy was deleted while the commit ran; nothing changed: stage again")
            }
            Err(e) => failed(
                &format!(
                    "media {}: staged copies {} are gone and undoing the commit failed (old keys: {})",
                    c.id,
                    missing.join(", "),
                    c.trash.join(", ")
                ),
                e,
            ),
        });
    }
    Ok(())
}

/// `POST /api/v1/media/{id}/clean/commit`. Cost: 3 D1 reads, one HEAD per part before the batch and one
/// after (at most 9 each), one D1 batch of 12 statements, the log entry, one R2 delete per old
/// object (at most 9) and one D1 delete: at most 33 subrequests of its own, about 37 with the
/// principal and the write counter (the Free plan allows 50).
pub async fn commit(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    require_on(ctx).await?;
    let m = ctx.store.get_media(MediaId(input.id())).await?;
    let sizes = sizes_of(&m)?;
    let stem = input
        .str("stem")
        .filter(|s| is_stem(s))
        .ok_or_else(|| invalid("stem", "16 hex characters"))?;
    let (Some(original), Some(list)) = (input.value("original"), input.value("variants")) else {
        return Err(invalid("original", "required"));
    };
    let (orig, parts) = checked_parts(&m, &sizes, stem, original, list)?;
    let r2 = bucket(ctx)?;
    let rid = ctx.request_id.as_str();
    // The same commit sent again after its answer was lost: the row already holds exactly
    // these copies. Finish its deletes (this item's trash keys only) instead of a 409.
    if m.r2_key == orig.key && sizes.iter().zip(&parts).all(|(v, s)| v.key == s.key) {
        let keys = ctx.store.media_trash(TRASH_PER_ITEM, Some(m.id)).await?;
        let (gone, left) = delete_all(ctx, &keys).await?;
        ctx.store.media_untrash(&gone).await?;
        return Ok(Reply::json(
            200,
            object(&[("old_keys_left", keys_json(&left))]),
        ));
    }
    let mut new_keys = vec![orig.key.clone()];
    new_keys.extend(parts.iter().map(|s| s.key.clone()));
    if !ctx.store.media_keys_in_use(&new_keys).await?.is_empty() {
        return Err(lost("a staged key is already used by an item"));
    }
    check_staged(&r2, &orig, &parts).await?;
    pause(ctx, "clean:before_batch").await;
    fail_at(ctx, "clean:before_batch", ErrorCode::Storage).await?;
    let mut names = vec![(
        last_segment(&m.r2_key).to_owned(),
        last_segment(&orig.key).to_owned(),
    )];
    names.extend(sizes.iter().zip(&parts).map(|(v, s)| {
        (
            last_segment(&v.key).to_owned(),
            last_segment(&s.key).to_owned(),
        )
    }));
    let mut trash = vec![m.r2_key.clone()];
    trash.extend(sizes.iter().map(|v| v.key.clone()));
    let sizes_json = new_sizes_json(&sizes, &parts);
    let mut nonce = [0u8; 16];
    ctx.crypto.random_bytes(&mut nonce)?;
    let run = base64url::hex(&nonce);
    let c = Commit {
        id: m.id.0,
        run: &run,
        old_key: &m.r2_key,
        old_variants_json: &m.variants_json,
        old_bytes: m.bytes,
        old_sha256: m.sha256.as_deref(),
        new_key: &orig.key,
        bytes: orig.bytes,
        sha256: &orig.sha256,
        variants_json: &sizes_json,
        names: &names,
        trash: &trash,
        now: ctx.now,
    };
    if !ctx.store.commit_media_clean(&c).await? {
        return Err(lost("the item changed since its parts were staged"));
    }
    changed(ctx, p, "media.clean", &m.id.0.to_string()).await;
    pause(ctx, "clean:after_batch").await;
    fail_at(ctx, "clean:after_batch", ErrorCode::Storage).await?;
    undo_if_gone(ctx, &r2, &c, &new_keys).await?;
    let (mut gone, mut left) = (Vec::new(), Vec::new());
    for (i, key) in trash.iter().enumerate() {
        match r2.delete(key.clone()).await {
            Ok(()) => gone.push(key.clone()),
            Err(e) => {
                worker::console_error!("[{rid}] media {}: old object {key} left: {e}", m.id.0);
                left.push(key.clone());
            }
        }
        if i == 0 {
            fail_at(ctx, "clean:mid_delete", ErrorCode::Storage).await?;
        }
    }
    // A failure here only leaves rows for objects already gone: the trash route deletes them
    // again (a missing object deletes fine) and forgets them.
    if let Err(e) = ctx.store.media_untrash(&gone).await {
        worker::console_error!("[{rid}] media {}: media_trash rows left: {e}", m.id.0);
    }
    Ok(Reply::json(
        200,
        object(&[("old_keys_left", keys_json(&left))]),
    ))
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

/// `POST /api/v1/media/clean/discard`. Cost: 2 D1 reads, one HEAD per key no row uses (at
/// most 30), one R2 `delete_multiple`.
pub async fn discard(ctx: &Ctx, input: &Input) -> Result<Reply> {
    require_on(ctx).await?;
    let keys = keys_of(input)?;
    let in_use = ctx.store.media_keys_in_use(&keys).await?;
    let r2 = bucket(ctx)?;
    let now = u64::try_from(ctx.now).unwrap_or_default();
    let min_age = discard_min_age(ctx);
    let (mut free, mut young) = (Vec::new(), Vec::new());
    for key in keys.into_iter().filter(|k| !in_use.contains(k)) {
        match r2.head(key.clone()).await {
            Ok(Some(o)) if now.saturating_sub(o.uploaded().as_millis()) < min_age => {
                young.push(key);
            }
            // Gone already counts as deleted, so a retry is idempotent.
            Ok(_) => free.push(key),
            Err(e) => return Err(failed(&format!("R2 head {key}"), e)),
        }
    }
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

/// `POST /api/v1/media/clean/trash`. Cost: 2 D1 reads, one R2 `delete_multiple`, one D1 delete.
pub async fn trash(ctx: &Ctx) -> Result<Reply> {
    require_on(ctx).await?;
    let limit = i64::try_from(MAX_KEYS).unwrap_or(100);
    let mut keys = ctx.store.media_trash(limit + 1, None).await?;
    let more = keys.len() > MAX_KEYS;
    keys.truncate(MAX_KEYS);
    let (deleted, failed_keys) = delete_all(ctx, &keys).await?;
    ctx.store.media_untrash(&deleted).await?;
    Ok(Reply::json(
        200,
        object(&[
            ("deleted", keys_json(&deleted)),
            ("failed", keys_json(&failed_keys)),
            ("more", Out::Bool(more)),
        ]),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = "AAAAAAAAAAAAAAAAAAAAAA";
    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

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
        assert!(!row_is_clean(
            &media("media/r/0123456789abcdef.jpg", "[]"),
            &[]
        ));
    }

    fn obj(key: &str, index: Option<i64>) -> Value {
        let mut f = vec![
            ("key".to_owned(), Value::Str(key.to_owned())),
            ("bytes".to_owned(), Value::Int(5)),
            ("sha256".to_owned(), Value::Str(SHA.to_owned())),
        ];
        if let Some(i) = index {
            f.push(("index".to_owned(), Value::Int(i)));
        }
        Value::Obj(f)
    }

    /// CPU of staging the largest original an upload allows (20 MiB JPEG with EXIF), for
    /// `scripts/perf`: the strip pass, plus SHA-256 in pure Rust as an upper bound (the Worker
    /// hashes with `WebCrypto`, native code). R2 get and put are I/O and not here. Free plan:
    /// 10 ms CPU a request.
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
        let hash = time(&|| {
            std::hint::black_box(plumblog_auth::sha256::sha256(&big));
        });
        eprintln!(
            "perf clean stage, 20 MiB JPEG: strip {strip:?}, sha256 (pure Rust, upper bound) {hash:?} natively (Free plan: 10ms CPU a request)"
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
