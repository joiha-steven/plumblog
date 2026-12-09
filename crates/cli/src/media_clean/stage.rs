//! Staging one item: each part (the original, then each size in `variants_json` order) read
//! from R2, stripped of every metadata block (`Mode::All`) and written to its final key
//! `media-clean/<22 base64url>/<16 hex stem>.<ext>` (a size `...-<width>-<sha256>.<ext>`).
//! Nothing a row or a post names changes here: the commit does that. Each copy reserves its
//! size against the daily upload cap first, as an upload does.

use super::r2::{self, Head};
use super::sql::{CLEAN_PREFIX, RELEASE_SQL, RESERVE_SQL};
use super::{CleanError, Ctx, DAY_MS, Row, Variant, last_segment, random, read_rows, variants};
use plumblog_auth::base64url;
use plumblog_auth::sha256::sha256;
use plumblog_model::api::MAX_MEDIA_BODY;
use plumblog_model::image_strip::{self, Mode};
use plumblog_model::media_types;

/// One cleaned copy as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub key: String,
    pub bytes: i64,
    /// R2's etag for it, as listed right after the put (`None` if R2 listed none).
    pub etag: Option<String>,
    /// A size's SHA-256 in hex (also in its key); `None` for the original.
    pub sha256: Option<String>,
}

/// An item whose every part is staged: the row as read before staging, its sizes, the stem
/// and the copies.
#[derive(Clone, Debug)]
pub struct Staged {
    pub row: Row,
    pub sizes: Vec<Variant>,
    pub original: Part,
    pub parts: Vec<Part>,
}

/// What staging one item came to. Every variant carries the keys staged so far, so the end of
/// the run can discard copies no commit took.
pub enum Outcome {
    Ready(Box<Staged>, Vec<String>),
    /// The row is marked stripped already: nothing to do.
    Clean(Vec<String>),
    /// The item, or a file of it, was deleted meanwhile.
    Gone(Vec<String>),
    /// Anything else: the run stops.
    Failed(CleanError, Vec<String>),
}

/// Tries [`new_stem`] makes before it gives up. A clash needs an old name that is all hex and
/// the start of the stem (or that starts with it): one in 16 for a one-character name, so 8
/// tries all clashing is about 2^-32 for any real item.
const STEM_TRIES: u32 = 8;

/// Whether `stem` would put an old file name of the item inside one of its new names, or a new
/// name inside an old one (`path_clash`, which the commit refuses): a new name is the stem and
/// then `.` or `-`, and old names are compared whole, so this is the safe side of that test.
fn stem_clashes(row: &Row, sizes: &[Variant], stem: &str) -> bool {
    std::iter::once(row.r2_key.as_str())
        .chain(sizes.iter().map(|v| v.key.as_str()))
        .map(last_segment)
        .any(|old| stem.starts_with(old) || old.starts_with(stem))
}

/// A random stem for the item, rolled again while it clashes with an old name (an item named
/// `1` through the API would otherwise get a broken link one time in 16).
fn new_stem(
    row: &Row,
    sizes: &[Variant],
    roll: &dyn Fn() -> Result<String, CleanError>,
) -> Result<String, CleanError> {
    for _ in 0..STEM_TRIES {
        let stem = roll()?;
        if !stem_clashes(row, sizes, &stem) {
            return Ok(stem);
        }
    }
    Err(CleanError::Internal(format!(
        "media {}: {STEM_TRIES} random stems all clashed with an old file name",
        row.id
    )))
}

fn random_stem() -> Result<String, CleanError> {
    Ok(base64url::hex(&random::<8>()?))
}

/// The file extension a random name gets for `mime` (the Worker's `ext_of`).
#[must_use]
pub fn ext_of(mime: &str) -> &'static str {
    media_types::find(mime).map_or("img", |t| t.ext)
}

/// One part's source: its key, type and width (`None` for the original).
struct Source<'a> {
    key: &'a str,
    mime: &'a str,
    width: Option<i64>,
}

enum PartOutcome {
    Done(Part),
    Gone,
}

/// Reserves `bytes` of today against the cap. `Ok(Some(day))` when it fit.
fn reserve(cx: &Ctx, bytes: i64) -> Result<Option<i64>, CleanError> {
    let day = (cx.now_ms)().div_euclid(DAY_MS);
    let r = cx.batch(&[(
        RESERVE_SQL.to_owned(),
        vec![day.to_string(), bytes.to_string(), cx.cap.to_string()],
    )])?;
    Ok((r.first().map_or(0, crate::d1::StatementResult::changes) > 0).then_some(day))
}

/// Copies one part, stripped, to a new key under the item's stem.
fn stage_part(cx: &Ctx, row: &Row, src: &Source, stem: &str) -> Result<PartOutcome, CleanError> {
    let cap = u64::try_from(MAX_MEDIA_BODY).unwrap_or(u64::MAX);
    let Some(body) = r2::get(cx.client, cx.site, src.key, cap).map_err(|e| cx.api(e))? else {
        return Ok(PartOutcome::Gone);
    };
    let stripped = image_strip::strip_with(src.mime, &body, Mode::All)
        .map_err(|_| CleanError::Unreadable { media_id: row.id })?;
    let cleaned = stripped.bytes.unwrap_or(body);
    let sum = src.width.map(|_| base64url::hex(&sha256(&cleaned)));
    let dir = base64url::encode(&random::<16>()?);
    let ext = ext_of(src.mime);
    let key = match (src.width, &sum) {
        (Some(w), Some(hex)) => format!("{CLEAN_PREFIX}{dir}/{stem}-{w}-{hex}.{ext}"),
        _ => format!("{CLEAN_PREFIX}{dir}/{stem}.{ext}"),
    };
    let bytes = i64::try_from(cleaned.len()).unwrap_or(i64::MAX);
    let Some(day) = reserve(cx, bytes)? else {
        return Err(CleanError::DailyQuota);
    };
    if let Err(e) = r2::put(cx.client, cx.site, &key, cleaned, src.mime) {
        // Given back so a failed put costs nothing; a failure here only leaves the cap lower.
        let _ = cx.batch(&[(
            RELEASE_SQL.to_owned(),
            vec![day.to_string(), bytes.to_string()],
        )]);
        return Err(cx.api(e));
    }
    let head = r2::head(cx.client, cx.site, &key).map_err(|e| cx.api(e))?;
    match head {
        Some(Head { size, etag, .. }) if i64::try_from(size).ok() == Some(bytes) => {
            Ok(PartOutcome::Done(Part {
                key,
                bytes,
                etag,
                sha256: sum,
            }))
        }
        _ => Err(CleanError::CopyMismatch {
            media_id: row.id,
            key,
        }),
    }
}

/// Stages every part of item `id`. Only the row's `stripped` mark says it is clean, never its
/// key: a photo uploaded before the mode can have a 16-hex name and keep its GPS. A row with
/// mark 0 is always copied, even with nothing to strip (the copy also drops the real file name).
pub fn stage_item(cx: &Ctx, id: i64) -> Outcome {
    stage_with(cx, id, &random_stem)
}

/// [`stage_item`] with the stem roll given (tests force a clash).
pub fn stage_with(cx: &Ctx, id: i64, roll: &dyn Fn() -> Result<String, CleanError>) -> Outcome {
    let mut keys = Vec::new();
    let row = match read_rows(cx, &[id]) {
        Ok(rows) => match rows.into_iter().next() {
            Some(r) => r,
            None => return Outcome::Gone(keys),
        },
        Err(e) => return Outcome::Failed(e, keys),
    };
    if row.stripped {
        return Outcome::Clean(keys);
    }
    // A PDF, Office file or video would be copied as it is and marked clean with its author or
    // location still inside: only a picture is ever cleaned (the read of what is left picks
    // pictures only; this holds if the row changed since).
    if !row.picture {
        return Outcome::Gone(keys);
    }
    let sizes = match variants(&row.variants_json) {
        Ok(s) => s,
        Err(reason) => {
            return Outcome::Failed(
                CleanError::RowInvalid {
                    media_id: id,
                    reason,
                },
                keys,
            );
        }
    };
    let stem = match new_stem(&row, &sizes, roll) {
        Ok(s) => s,
        Err(e) => return Outcome::Failed(e, keys),
    };
    let sources = std::iter::once(Source {
        key: &row.r2_key,
        mime: &row.mime,
        width: None,
    })
    .chain(sizes.iter().map(|v| Source {
        key: &v.key,
        mime: &v.mime,
        width: Some(v.width),
    }));
    let mut done = Vec::new();
    for src in sources {
        match stage_part(cx, &row, &src, &stem) {
            Ok(PartOutcome::Done(p)) => {
                keys.push(p.key.clone());
                done.push(p);
            }
            Ok(PartOutcome::Gone) => return Outcome::Gone(keys),
            Err(e) => return Outcome::Failed(e, keys),
        }
    }
    let original = done.remove(0);
    Outcome::Ready(
        Box::new(Staged {
            row,
            sizes,
            original,
            parts: done,
        }),
        keys,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str) -> Row {
        Row {
            id: 7,
            r2_key: key.into(),
            mime: "image/jpeg".into(),
            bytes: 1,
            variants_json: "[]".into(),
            sha256: None,
            stripped: false,
            clean_run: None,
            picture: true,
        }
    }

    #[test]
    fn a_stem_clashes_with_an_old_name_it_starts_with_or_that_starts_it() {
        let size = |k: &str| Variant {
            key: k.into(),
            mime: "image/avif".into(),
            width: 480,
            height: 0,
        };
        assert!(stem_clashes(&row("media/r/1"), &[], "1f3a5c7e9b0d2f4a"));
        assert!(stem_clashes(
            &row("media/r/heron.jpg"),
            &[size("media/r/1f3a5c7e9b0d2f4a-480-aa.avif")],
            "1f3a5c7e9b0d2f4a"
        ));
        assert!(!stem_clashes(
            &row("media/r/heron.jpg"),
            &[],
            "1f3a5c7e9b0d2f4a"
        ));
        // Rolled again while it clashes; eight clashes in a row give up.
        let rolls = std::cell::Cell::new(0);
        let roll = || {
            rolls.set(rolls.get() + 1);
            Ok(if rolls.get() < 3 {
                "1aaaaaaaaaaaaaaa"
            } else {
                "bbbbbbbbbbbbbbbb"
            }
            .to_string())
        };
        assert_eq!(
            new_stem(&row("media/r/1"), &[], &roll).unwrap(),
            "bbbbbbbbbbbbbbbb"
        );
        assert!(matches!(
            new_stem(&row("media/r/1"), &[], &|| Ok("1aaaaaaaaaaaaaaa".into())),
            Err(CleanError::Internal(_))
        ));
    }
}
