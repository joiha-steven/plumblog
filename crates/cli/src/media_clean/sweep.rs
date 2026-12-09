//! Deleting what a clean leaves: the old objects commits queued in `media_trash` (the trash),
//! and cleaned copies no row uses (the discard). Neither can reach a file in use: the trash
//! never lists a key any row names and checks every file its items use now exists before it
//! deletes anything; the discard takes only `media-clean/` keys at least five minutes old that
//! no row names by key or by stem, read right before it deletes.

use super::r2;
use super::sql::{
    CLEAN_END, CLEAN_PREFIX, IN_USE_SQL, STEMS_IN_USE_SQL, TRASH_SQL, UNTRASH_SQL, json_list,
};
use super::{CleanError, Ctx, variants};
use crate::deploy;
use plumblog_model::api::{
    CLEAN_DISCARD_MIN_AGE_MS, CLEAN_TRASH_MIN_AGE_MS, MAX_CLEAN_DISCARD_KEYS, MAX_CLEAN_TRASH_HEADS,
};
use serde_json::Value;
use std::collections::BTreeSet;

/// Trash keys one pass deletes (the Worker's bound, kept so a pass costs what it did).
const MAX_KEYS: usize = 100;

/// What one trash pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Trashed {
    pub deleted: Vec<String>,
    pub failed: Vec<String>,
    /// Call again now: more keys are old enough.
    pub more: bool,
    /// Keys queued less than [`CLEAN_TRASH_MIN_AGE_MS`] ago, kept for a later pass.
    pub young: Vec<String>,
}

struct TrashRow {
    key: String,
    media_id: i64,
    /// The item's current `r2_key` and `variants_json`; `None` when it was deleted.
    live: Option<(String, String)>,
    young: bool,
}

fn trash_rows(cx: &Ctx, limit: usize, young_after: i64) -> Result<Vec<TrashRow>, CleanError> {
    let rows = cx.rows(TRASH_SQL, &[&limit.to_string(), &young_after.to_string()])?;
    rows.iter()
        .map(|r| {
            let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
            Some(TrashRow {
                key: s("key")?,
                media_id: r.get("media_id")?.as_i64()?,
                live: s("r2_key").zip(s("variants_json")),
                young: r.get("young")?.as_i64()? != 0,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| CleanError::Internal("a media_trash row without key or item".into()))
}

/// The keys an item uses now (its original and every size).
fn live_keys(id: i64, r2_key: &str, variants_json: &str) -> Result<Vec<String>, CleanError> {
    let sizes = variants(variants_json).map_err(|reason| CleanError::RowInvalid {
        media_id: id,
        reason,
    })?;
    let mut keys = vec![r2_key.to_owned()];
    keys.extend(sizes.into_iter().map(|v| v.key));
    Ok(keys)
}

/// One trash pass: deletes old keys commits queued, whole items at a time while the files they
/// use now fit [`MAX_CLEAN_TRASH_HEADS`] checks. One of those files missing (a commit whose
/// copies went and whose undo did not run, or any other loss) deletes nothing: `Missing`, since
/// the old file may be the only copy left.
///
/// # Errors
/// `Missing`, or D1's or R2's error.
pub fn trash_pass(cx: &Ctx) -> Result<Trashed, CleanError> {
    let all = trash_rows(cx, MAX_KEYS + 1, (cx.now_ms)() - CLEAN_TRASH_MIN_AGE_MS)?;
    // Young rows come last, so the ones to delete now are the first.
    let (young, rows): (Vec<_>, Vec<_>) = all.into_iter().partition(|r| r.young);
    let young: Vec<String> = young.into_iter().map(|r| r.key).collect();
    let mut more = rows.len() > MAX_KEYS;
    let (mut keys, mut checks): (Vec<String>, Vec<(i64, String)>) = (Vec::new(), Vec::new());
    let mut item: Option<i64> = None;
    for r in rows.iter().take(MAX_KEYS) {
        if item != Some(r.media_id) {
            let live = match &r.live {
                Some((key, sizes)) => live_keys(r.media_id, key, sizes)?,
                None => Vec::new(),
            };
            // The first item always fits: an original and at most 8 sizes.
            if item.is_some() && checks.len() + live.len() > MAX_CLEAN_TRASH_HEADS {
                more = true;
                break;
            }
            checks.extend(live.into_iter().map(|k| (r.media_id, k)));
            item = Some(r.media_id);
        }
        keys.push(r.key.clone());
    }
    let mut missing = Vec::new();
    for (id, key) in &checks {
        match r2::head(cx.client, cx.site, key) {
            Ok(Some(_)) => {}
            Ok(None) => missing.push(format!("media {id}: {key}")),
            Err(e) => missing.push(format!("media {id}: {key} ({})", e.detail)),
        }
    }
    if !missing.is_empty() {
        return Err(CleanError::Missing(missing));
    }
    let (mut deleted, mut failed) = (Vec::new(), Vec::new());
    for key in keys {
        match r2::delete(cx.client, cx.site, &key) {
            Ok(()) => deleted.push(key),
            Err(_) => failed.push(key),
        }
    }
    if !deleted.is_empty() {
        cx.batch(&[(UNTRASH_SQL.to_owned(), vec![json_list(&deleted)])])?;
    }
    Ok(Trashed {
        deleted,
        failed,
        more,
        young,
    })
}

/// A cleaned key: `media-clean/<22 base64url>/<16 hex>.<ext>`, or for a size
/// `media-clean/<22 base64url>/<16 hex>-<width>-<64 hex>.<ext>`. Its stem, if it is one.
#[must_use]
pub fn clean_stem(key: &str) -> Option<&str> {
    let hex = |s: &str, n: usize| {
        s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let (dir, name) = key.strip_prefix(CLEAN_PREFIX)?.split_once('/')?;
    let dir_ok = dir.len() == 22
        && dir
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !dir_ok || name.contains('/') {
        return None;
    }
    let (base, ext) = name.rsplit_once('.')?;
    if !["jpg", "png", "webp", "avif", "gif"].contains(&ext) {
        return None;
    }
    let (stem, rest) = base.split_at_checked(16)?;
    if !hex(stem, 16) {
        return None;
    }
    if !rest.is_empty() {
        let (w, sha) = rest.strip_prefix('-')?.split_once('-')?;
        let ok = !w.is_empty()
            && !w.starts_with('0')
            && w.len() <= 5
            && w.bytes().all(|b| b.is_ascii_digit());
        if !ok || !hex(sha, 64) {
            return None;
        }
    }
    Some(stem)
}

/// A spare copy and when R2 says it was written (`None` if not listed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spare {
    pub key: String,
    pub modified: Option<String>,
}

/// What a discard did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Discarded {
    pub deleted: usize,
    pub young: usize,
}

/// Whether R2's `last_modified` is at least the discard's minimum age before `now`. ISO 8601
/// UTC times of one shape compare as text, to the second.
fn old_enough(now: i64, modified: &str) -> bool {
    let cutoff = deploy::utc(now - i64::try_from(CLEAN_DISCARD_MIN_AGE_MS).unwrap_or(0)).0;
    match (modified.get(..19), cutoff.get(..19)) {
        (Some(at), Some(cut)) => at <= cut,
        _ => false,
    }
}

/// Deletes the spare copies at least five minutes old that no row names, by key or by stem
/// (every copy of a run whose commit landed stays with that run), [`MAX_CLEAN_DISCARD_KEYS`] at
/// a time. The references are read per group right before its deletes: the five minutes count
/// from the stage, so a slow commit can land while a discard runs, and its row then names the
/// copies. A copy R2 did not list is looked up first; gone already counts as deleted.
///
/// # Errors
/// D1's or R2's error.
pub fn discard(cx: &Ctx, spares: &[Spare]) -> Result<Discarded, CleanError> {
    let now = (cx.now_ms)();
    let mut out = Discarded::default();
    for chunk in spares.chunks(MAX_CLEAN_DISCARD_KEYS) {
        let mut old = Vec::new();
        for s in chunk {
            let Some(stem) = clean_stem(&s.key) else {
                continue;
            };
            let modified = if let Some(m) = &s.modified {
                Some(m.clone())
            } else {
                let Some(h) = r2::head(cx.client, cx.site, &s.key).map_err(|e| cx.api(e))? else {
                    out.deleted += 1;
                    continue;
                };
                h.modified
            };
            if modified.as_deref().is_some_and(|m| old_enough(now, m)) {
                old.push((s.key.clone(), stem.to_owned()));
            } else {
                out.young += 1;
            }
        }
        if old.is_empty() {
            continue;
        }
        let keys: Vec<String> = old.iter().map(|(k, _)| k.clone()).collect();
        let stems: Vec<String> = old.iter().map(|(_, s)| s.clone()).collect();
        let used: BTreeSet<String> = cx
            .rows(IN_USE_SQL, &[&json_list(&keys), CLEAN_PREFIX, CLEAN_END])?
            .iter()
            .filter_map(|r| r.get("key").and_then(Value::as_str).map(str::to_string))
            .collect();
        let used_stems: BTreeSet<String> = cx
            .rows(STEMS_IN_USE_SQL, &[&json_list(&stems)])?
            .iter()
            .filter_map(|r| r.get("stem").and_then(Value::as_str).map(str::to_string))
            .collect();
        for (key, stem) in old {
            if used.contains(&key) || used_stems.contains(&stem) {
                continue;
            }
            r2::delete(cx.client, cx.site, &key).map_err(|e| cx.api(e))?;
            out.deleted += 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_parse_only_in_the_clean_shape() {
        let dir = "abcdefghijklmnopqrstuv";
        let sha = "a".repeat(64);
        assert_eq!(
            clean_stem(&format!("media-clean/{dir}/0123456789abcdef.jpg")),
            Some("0123456789abcdef")
        );
        assert_eq!(
            clean_stem(&format!(
                "media-clean/{dir}/0123456789abcdef-480-{sha}.avif"
            )),
            Some("0123456789abcdef")
        );
        for bad in [
            "media/1/0123456789abcdef.jpg".to_string(),
            "media-clean/short/0123456789abcdef.jpg".to_string(),
            format!("media-clean/{dir}/0123456789ABCDEF.jpg"),
            format!("media-clean/{dir}/0123456789abcdef.exe"),
            format!("media-clean/{dir}/0123456789abcdef-0480-{sha}.avif"),
            format!("media-clean/{dir}/0123456789abcdef-480-abc.avif"),
            format!("media-clean/{dir}/x/0123456789abcdef.jpg"),
        ] {
            assert_eq!(clean_stem(&bad), None, "{bad}");
        }
    }

    #[test]
    fn a_copy_is_old_enough_after_five_minutes_to_the_second() {
        let now = 1_790_000_000_000;
        let at = |ms: i64| deploy::utc(ms).0;
        assert!(old_enough(now, &at(now - 5 * 60 * 1000)));
        assert!(!old_enough(now, &at(now - 5 * 60 * 1000 + 1000)));
        assert!(!old_enough(now, "garbage"));
    }
}
