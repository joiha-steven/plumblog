//! The code step of a password sign-in (docs/decisions/2026-12-14-two-step-sign-in.md): the
//! password route hands out a challenge instead of a session, and
//! `POST /api/auth/login/two-step` trades it and a code for the session.

use plumblog_auth::{Crypto as _, base64url};
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{
    CHALLENGE_TRIES, Proof, TwoStepChallenge, TwoStepStore as _, User, UserStore as _,
};

use super::two_step_codes::{self, Code};
use super::two_step_lock;
use crate::api::body::{Fields, Out, object};
use crate::api::limit::{self, Keys};
use crate::api::{Ctx, Principal, Reply, demo};

/// `POST /api/auth/login/two-step`.
pub const PATH: &str = "/api/auth/login/two-step";
/// Random bytes in a challenge (43 base64url characters).
const CHALLENGE_BYTES: usize = 32;
/// How long the code step waits after the password.
const CHALLENGE_MS: i64 = 5 * 60 * 1000;

fn expired(detail: &str) -> Error {
    Error::new(ErrorCode::TwoStepExpired, detail)
}

/// After the password verified (and every other sign-in check passed): when `user` has
/// two-step on, the answer that asks for a code, with no session; `None` lets the password
/// sign-in go on. `proof` is the password hash that verified (after any rehash).
pub(in crate::api) async fn challenge(
    ctx: &Ctx,
    user: &User,
    proof: &Proof,
) -> Result<Option<Reply>> {
    let on = ctx
        .store
        .two_step(user.id)
        .await?
        .is_some_and(|t| t.enabled_at.is_some());
    if !on {
        return Ok(None);
    }
    // Fails closed: a password sign-in always has a password proof.
    let Proof::Password(password_hash) = proof else {
        return Err(Error::new(
            ErrorCode::Internal,
            "two-step: sign-in proof is not a password",
        ));
    };
    if let Err(e) = ctx.store.delete_expired_two_step_challenges(ctx.now).await {
        // Expired ones never validate; the next sign-in sweeps again.
        worker::console_error!(
            "[{}] sweeping expired two-step challenges failed: {e}",
            ctx.request_id.as_str()
        );
    }
    let mut raw = [0u8; CHALLENGE_BYTES];
    ctx.crypto.random_bytes(&mut raw)?;
    let challenge = base64url::encode(&raw);
    let stored = TwoStepChallenge {
        user_id: user.id,
        proof: password_hash.clone(),
        tries: 0,
        expires_at: ctx.now + CHALLENGE_MS,
    };
    ctx.store
        .put_two_step_challenge(&two_step_codes::hash(ctx, &challenge).await?, stored)
        .await?;
    Ok(Some(Reply::json(
        200,
        object(&[
            ("two_step", Out::Bool(true)),
            ("challenge", Out::Str(challenge)),
        ]),
    )))
}

/// Puts a taken challenge back (a refused gate, a wrong code), so the person can go on.
async fn put_back(ctx: &Ctx, hash: &str, c: TwoStepChallenge) {
    if let Err(e) = ctx.store.put_two_step_challenge(hash, c).await {
        worker::console_error!(
            "[{}] putting a two-step challenge back failed: {e}",
            ctx.request_id.as_str()
        );
    }
}

/// `POST /api/auth/login/two-step {challenge, code}`: the challenge is taken first (single
/// use, so two requests with it cannot both pass), then the sign-in limiter counts the
/// attempt under the address and the user's own lock ([`two_step_lock`]); a wrong code puts
/// the challenge back with one try more, until [`CHALLENGE_TRIES`].
pub async fn finish(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let f = Fields::parse(body, &["challenge", "code", "turnstile_token"])?;
    let code = Code::parse(f.req("code")?)?;
    let hash = two_step_codes::hash(ctx, f.req("challenge")?).await?;
    let turnstile = f.opt("turnstile_token")?;
    let Some(taken) = ctx.store.take_two_step_challenge(&hash, ctx.now).await? else {
        // Counted on the address, so guessing challenges is limited like guessing passwords.
        let keys = Keys::address(ctx).await?;
        let attempt = limit::check(ctx, &keys, turnstile).await?;
        limit::failed(ctx, &attempt, None, "two-step code").await;
        return Err(expired("challenge unknown, used or timed out"));
    };
    let keys = Keys::address(ctx).await?;
    let counted = match limit::check(ctx, &keys, turnstile).await {
        Ok(a) => two_step_lock::count(ctx, taken.user_id)
            .await
            .map(|c| (a, c)),
        Err(e) => Err(e),
    };
    let (attempt, counted) = match counted {
        Ok(both) => both,
        Err(e) => {
            // Locked or Turnstile needed: the challenge stays for a retry (with a token, or
            // once the lock is over).
            put_back(ctx, &hash, taken).await;
            return Err(e);
        }
    };
    let user = ctx.store.get_user(taken.user_id).await?;
    let row = ctx
        .store
        .two_step(user.id)
        .await?
        .filter(|t| t.enabled_at.is_some());
    let (Some(row), None) = (row, user.disabled_at) else {
        return Err(expired("account disabled or two-step turned off meanwhile"));
    };
    if !two_step_codes::check(ctx, user.id, &row, &code).await? {
        limit::failed(ctx, &attempt, Some(user.id), "two-step code").await;
        two_step_lock::wrong(ctx, &counted, "sign_in").await;
        let tries = taken.tries + 1;
        if tries >= CHALLENGE_TRIES {
            return Err(expired("too many wrong codes"));
        }
        put_back(ctx, &hash, TwoStepChallenge { tries, ..taken }).await;
        return Err(Error::new(ErrorCode::TwoStepWrong, "wrong two-step code"));
    }
    limit::succeeded(ctx, &keys).await?;
    two_step_lock::correct(ctx, &counted).await?;
    let (shown, _) = demo::elevate(demo::enabled(&ctx.env), user);
    super::sign_in(
        ctx,
        p,
        &shown,
        Proof::Password(taken.proof),
        200,
        "two-step",
    )
    .await
}
