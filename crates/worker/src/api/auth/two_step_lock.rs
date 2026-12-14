//! The per-user lock on wrong two-step codes (docs/architecture/rate-limits.md): every
//! [`CODE_LOCK_EVERY`]th wrong code in a row locks the user's codes, longer each time and from
//! any address, so having the password is not enough to guess the code at the sign-in limit's
//! pace. A correct code clears it. One `login_failures` row under `twostep:<user id>`.

use plumblog_auth::ratelimit::{
    CODE_KEEP_MS, CODE_LOCK_EVERY, CODE_LOCK_FIRST_MS, CODE_LOCK_MAX_MS, WINDOW_MS,
};
use plumblog_model::{Error, ErrorCode, Result, UserId};
use plumblog_store::{GrowingLock, LoginLimitStore as _};
use plumblog_syslog::EventKind;

use crate::api::Ctx;
use crate::api::limit;

const LOCK: GrowingLock = GrowingLock {
    every: CODE_LOCK_EVERY,
    first_ms: CODE_LOCK_FIRST_MS,
    max_ms: CODE_LOCK_MAX_MS,
    keep_ms: CODE_KEEP_MS,
    window_ms: WINDOW_MS,
};

/// One code attempt, counted as wrong before its code is checked.
pub(super) struct Counted {
    key: String,
    user: UserId,
    count: i64,
}

async fn key(ctx: &Ctx, user: UserId) -> Result<String> {
    limit::hash_key(ctx, &format!("twostep:{}", user.0)).await
}

/// Counts this attempt for `user` up front, so parallel guesses get at most
/// [`CODE_LOCK_EVERY`] checks per lock. While a lock holds: `Locked`, nothing written, and the
/// code is never checked.
///
/// # Errors
///
/// `Locked`; storage and crypto errors pass through.
pub(super) async fn count(ctx: &Ctx, user: UserId) -> Result<Counted> {
    let key = key(ctx, user).await?;
    let c = ctx.store.count_toward_lock(&key, ctx.now, LOCK).await?;
    if !c.counted {
        return Err(Error::new(
            ErrorCode::Locked,
            format!(
                "two-step codes of user {} locked until {} after {} wrong in a row",
                user.0, c.until, c.count
            ),
        ));
    }
    Ok(Counted {
        key,
        user,
        count: c.count,
    })
}

/// The code was right: the count starts again.
///
/// # Errors
///
/// Storage errors pass through.
pub(super) async fn correct(ctx: &Ctx, c: &Counted) -> Result<()> {
    ctx.store.clear_failures(&c.key).await
}

/// The code was wrong: the attempt stays counted; the owner's log entry (never the code).
/// `during`: `sign_in`, `recovery_codes` or `off`.
pub(super) async fn wrong(ctx: &Ctx, c: &Counted, during: &str) {
    let mut e = ctx
        .event(EventKind::TwoStepFailed, Some(c.user))
        .subject(during)
        .field("wrong", &c.count.to_string());
    if let Some(ms) = LOCK.lock_ms(c.count) {
        e = e.field("locked_minutes", &(ms / 60_000).to_string());
    }
    ctx.syslog(e).await;
}

/// Wrong codes in a row for `user` (since the last correct code, which a code sign-in is):
/// `two_step.wrong_since_sign_in` of `GET /api/auth/me`. One read.
///
/// # Errors
///
/// Storage and crypto errors pass through.
pub(super) async fn wrong_so_far(ctx: &Ctx, user: UserId) -> Result<i64> {
    let key = key(ctx, user).await?;
    let rows = ctx.store.failures(&[&key], ctx.now, WINDOW_MS).await?;
    Ok(rows.first().map_or(0, |r| r.0))
}
