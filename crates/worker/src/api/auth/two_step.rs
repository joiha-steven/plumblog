//! `/api/auth/two-step/*`: turning two-step sign-in on and off and new recovery codes, for the
//! signed-in user's own account only (docs/decisions/2026-12-14-two-step-sign-in.md). Session
//! only: `api::route` refuses API tokens on `/api/auth/`.

use plumblog_auth::{Crypto as _, totp};
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{SettingsStore as _, TwoStep, TwoStepStore as _, User};
use plumblog_syslog::EventKind;

use super::two_step_codes::{self, Code};
use super::two_step_lock;
use super::two_step_qr::qr_path;
use crate::api::body::{Fields, Out, json_string, object};
use crate::api::limit::{self, Keys};
use crate::api::{Ctx, Principal, Reply};

pub const SETUP: &str = "/api/auth/two-step/setup";
pub const ENABLE: &str = "/api/auth/two-step/enable";
pub const RECOVERY: &str = "/api/auth/two-step/recovery";
pub const DISABLE: &str = "/api/auth/two-step/disable";

/// The `POST` paths [`route`] answers.
pub const PATHS: &[&str] = &[
    SETUP,
    ENABLE,
    RECOVERY,
    DISABLE,
    super::two_step_login::PATH,
];

/// The two-step routes (`POST`, one of [`PATHS`]), for `api::route`.
pub async fn route(ctx: &Ctx, p: &Principal, path: &str, body: &[u8]) -> Result<Reply> {
    match path {
        SETUP => setup(ctx, p, body).await,
        ENABLE => enable(ctx, p, body).await,
        RECOVERY => recovery(ctx, p, body).await,
        DISABLE => disable(ctx, p, body).await,
        _ => super::two_step_login::finish(ctx, p, body).await,
    }
}

/// `"two_step"` of `GET /api/auth/me`.
pub(super) async fn status_json(ctx: &Ctx, user: &User) -> Result<String> {
    let row = ctx.store.two_step(user.id).await?;
    let on = row.as_ref().is_some_and(|t| t.enabled_at.is_some());
    let left = row
        .filter(|t| t.enabled_at.is_some())
        .map_or(0, |t| t.recovery_left);
    // Read only with two-step on: other accounts have no codes to guess.
    let wrong = if on {
        two_step_lock::wrong_so_far(ctx, user.id).await?
    } else {
        0
    };
    Ok(object(&[
        ("on", Out::Bool(on)),
        ("recovery_left", Out::Int(i64::from(left))),
        ("has_password", Out::Bool(user.password_hash.is_some())),
        ("wrong_since_sign_in", Out::Int(wrong)),
    ]))
}

fn conflict(detail: &str) -> Error {
    Error::new(ErrorCode::Conflict, detail)
}

fn wrong_code() -> Error {
    Error::new(ErrorCode::TwoStepWrong, "wrong two-step code")
}

/// `current_password` is required here: missing is `ReauthRequired`, as for passkeys.
async fn require_current(ctx: &Ctx, user: &User, f: &Fields) -> Result<()> {
    if f.opt("current_password")?.is_none() {
        return Err(Error::new(
            ErrorCode::ReauthRequired,
            "current_password is required",
        ));
    }
    super::check_current(ctx, user, f).await
}

async fn changed(ctx: &Ctx, p: &Principal, user: &User, action: &str) {
    ctx.syslog(
        p.event(ctx, EventKind::TwoStepChanged)
            .subject(&format!("user {}", user.id.0))
            .field("action", action),
    )
    .await;
}

fn codes_json(codes: &[String]) -> String {
    let items: Vec<String> = codes.iter().map(|c| format!("\"{c}\"")).collect();
    format!("[{}]", items.join(","))
}

/// `issuer` of the authenticator entry: the site title, else this site's host.
async fn issuer(ctx: &Ctx) -> Result<String> {
    let title = ctx
        .store
        .get_setting("title")
        .await?
        .and_then(|v| json_string(&v));
    if let Some(t) = title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
        return Ok(t);
    }
    let origin = ctx.request_origin.as_str();
    Ok(origin
        .split_once("://")
        .map_or(origin, |(_, h)| h)
        .to_owned())
}

/// `POST /api/auth/two-step/setup {current_password}`: a new pending secret (replacing an
/// unfinished one), shown this once.
async fn setup(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let user = p.session_user()?;
    let f = Fields::parse(body, &["current_password", "turnstile_token"])?;
    if user.password_hash.is_none() {
        return Err(Error::new(
            ErrorCode::TwoStepNoPassword,
            "passkey-only account: two-step guards password sign-in only",
        ));
    }
    require_current(ctx, user, &f).await?;
    if ctx
        .store
        .two_step(user.id)
        .await?
        .is_some_and(|t| t.enabled_at.is_some())
    {
        return Err(conflict("two-step is already on"));
    }
    let mut raw = [0u8; totp::SECRET_LEN];
    ctx.crypto.random_bytes(&mut raw)?;
    let sealed = two_step_codes::seal(ctx, user.id, &raw).await?;
    ctx.store.start_two_step(user.id, &sealed, ctx.now).await?;
    let uri = totp::otpauth_uri(&issuer(ctx).await?, &user.login, &raw);
    let (size, path) = qr_path(&uri)
        .ok_or_else(|| Error::new(ErrorCode::Internal, "otpauth URI too long for a QR code"))?;
    let qr = object(&[
        ("size", Out::Int(i64::from(size))),
        ("path", Out::Str(path)),
    ]);
    Ok(Reply::json(
        200,
        object(&[
            ("secret", Out::Str(totp::base32(&raw))),
            ("uri", Out::Str(uri)),
            ("qr", Out::Raw(qr)),
        ]),
    ))
}

/// `POST /api/auth/two-step/enable {code}`: the first code turns it on; every other session
/// ends and this one rotates.
async fn enable(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let user = p.session_user()?;
    let f = Fields::parse(body, &["code"])?;
    let Code::Totp(digits) = Code::parse(f.req("code")?)? else {
        return Err(wrong_code());
    };
    let row = ctx.store.two_step(user.id).await?;
    let Some(row) = row.filter(|t| t.enabled_at.is_none()) else {
        return Err(conflict("no two-step setup is pending"));
    };
    let secret = two_step_codes::open(ctx, user.id, &row.secret_sealed).await?;
    let Some(step) = secret.and_then(|s| totp::verify(&s, &digits, ctx.now, 0)) else {
        return Err(wrong_code());
    };
    let (codes, hashes) = two_step_codes::new_recovery_codes(ctx).await?;
    let keep = p
        .session_hash()
        .ok_or_else(|| Error::new(ErrorCode::Unauthenticated, "no session"))?;
    let (session, cookie) = super::new_session(ctx, user.id, p.session_proof()?).await?;
    let ended = ctx
        .store
        .enable_two_step(
            user.id,
            &row.secret_sealed,
            step,
            &hashes,
            keep,
            session,
            ctx.now,
        )
        .await?;
    changed(ctx, p, user, "on").await;
    let reply = Reply::json(
        200,
        object(&[
            ("recovery_codes", Out::Raw(codes_json(&codes))),
            ("ended", Out::Int(i64::try_from(ended).unwrap_or(i64::MAX))),
        ]),
    );
    Ok(reply.with_cookie(cookie))
}

/// The password and then a current code (a recovery code used here is spent), for turning
/// off and new recovery codes (`during`, for the log). Wrong codes count per address and under
/// the user's own lock, as at sign-in.
async fn prove(ctx: &Ctx, user: &User, body: &[u8], during: &str) -> Result<TwoStep> {
    let f = Fields::parse(body, &["current_password", "code", "turnstile_token"])?;
    let code = Code::parse(f.req("code")?)?;
    let row = ctx.store.two_step(user.id).await?;
    let Some(row) = row.filter(|t| t.enabled_at.is_some()) else {
        return Err(conflict("two-step is off"));
    };
    require_current(ctx, user, &f).await?;
    let keys = Keys::address(ctx).await?;
    let attempt = limit::check_signed_in(ctx, &keys, f.opt("turnstile_token")?).await?;
    let counted = two_step_lock::count(ctx, user.id).await?;
    if two_step_codes::check(ctx, user.id, &row, &code).await? {
        limit::succeeded(ctx, &keys).await?;
        two_step_lock::correct(ctx, &counted).await?;
        return Ok(row);
    }
    limit::failed(ctx, &attempt, Some(user.id), "two-step code").await;
    two_step_lock::wrong(ctx, &counted, during).await;
    Err(wrong_code())
}

/// `POST /api/auth/two-step/recovery {current_password, code}`: ten new recovery codes; the
/// old ones stop working.
async fn recovery(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let user = p.session_user()?;
    prove(ctx, user, body, "recovery_codes").await?;
    let (codes, hashes) = two_step_codes::new_recovery_codes(ctx).await?;
    if !ctx.store.replace_recovery_codes(user.id, &hashes).await? {
        return Err(conflict("two-step was turned off meanwhile"));
    }
    changed(ctx, p, user, "recovery_codes").await;
    Ok(Reply::json(
        200,
        object(&[("recovery_codes", Out::Raw(codes_json(&codes)))]),
    ))
}

/// `POST /api/auth/two-step/disable {current_password, code}`: off; ends no session.
async fn disable(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let user = p.session_user()?;
    prove(ctx, user, body, "off").await?;
    if !ctx.store.disable_two_step(user.id).await? {
        return Err(conflict("two-step was turned off meanwhile"));
    }
    changed(ctx, p, user, "off").await;
    Ok(Reply::empty())
}
