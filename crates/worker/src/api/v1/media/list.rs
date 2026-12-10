//! Listing the library: keyset paging and the `missing_sizes` scan.

use plumblog_auth::base64url;
use plumblog_model::api::{DEFAULT_LIMIT, MAX_LIMIT};
use plumblog_model::media_types::{self};
use plumblog_model::{MediaId, Result};
use plumblog_store::{Media, MediaQuery, MediaStore};

use super::super::Input;
use super::{invalid, lacks_sizes, media_json};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};

pub(super) fn decode_cursor(text: &str) -> Result<(i64, MediaId)> {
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
pub(super) const SCAN_PAGE: u32 = MAX_LIMIT;
pub(super) const SCAN_READS: usize = 3;

pub(super) fn cursor_of(m: &Media) -> (i64, MediaId) {
    (m.created_at, m.id)
}

/// Up to `limit` items that lack sizes, newest first, from `base` on, and the keyset position
/// to continue from (`None` when nothing is left). The position is the last row looked at, so
/// a page can be short or empty while more follow: the caller follows the cursor.
pub(super) async fn scan_missing<S: MediaStore>(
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
