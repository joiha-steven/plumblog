//! The per-address limit on comment attempts: reads and writes the shared limiter table.
//! The numbers are `plumblog_comments::COMMENTS_*`; the address key is sign-in's.

use crate::api::Ctx;
use crate::api::limit::address_key;
use plumblog_comments::{COMMENTS_PER_WINDOW, COMMENTS_WINDOW_MS};
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::LoginLimitStore;

fn comments_limited(count: i64, since: i64) -> Error {
    Error::new(
        ErrorCode::CommentRateLimited,
        format!("{count} from this address since {since}, limit {COMMENTS_PER_WINDOW}"),
    )
}

/// Before Turnstile is asked: refuses an address already at [`COMMENTS_PER_WINDOW`] from one
/// read, so it costs no write and no siteverify call.
///
/// # Errors
///
/// `CommentRateLimited` at the cap; storage and crypto errors pass through.
pub async fn comment_precheck(ctx: &Ctx) -> Result<()> {
    let Some(key) = address_key(ctx, "comments", "comment attempt").await? else {
        return Ok(());
    };
    let (count, since) = ctx
        .store
        .failures(&[&key], ctx.now, COMMENTS_WINDOW_MS)
        .await?
        .first()
        .copied()
        .unwrap_or((0, 0));
    if count >= COMMENTS_PER_WINDOW {
        return Err(comments_limited(count, since));
    }
    Ok(())
}

/// After Turnstile passed: counts the attempt in one atomic upsert, so concurrent attempts
/// cannot all slip under the cap that [`comment_precheck`] read.
///
/// # Errors
///
/// `CommentRateLimited` when the count would pass [`COMMENTS_PER_WINDOW`]; storage and crypto
/// errors pass through.
pub async fn comment_record(ctx: &Ctx) -> Result<()> {
    let Some(key) = address_key(ctx, "comments", "comment attempt").await? else {
        return Ok(());
    };
    let r = ctx
        .store
        .record_failure(&key, ctx.now, COMMENTS_WINDOW_MS, COMMENTS_PER_WINDOW)
        .await?;
    if r.counted {
        Ok(())
    } else {
        Err(comments_limited(r.count, r.window_start))
    }
}
