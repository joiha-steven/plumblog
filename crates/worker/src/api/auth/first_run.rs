//! The first owner of a site installed with the Deploy to Cloudflare button, which has no
//! `blog setup` to print a setup code (docs/decisions/2026-12-08-first-run-setup.md). The
//! owner typed a `SETUP_SECRET` into the button's form; `/api/auth/setup` takes it in place of
//! the code while no user exists. Everything else is the code path's: the same limiter counts
//! every attempt, the same log entries, the same atomic "no user yet" guard.

use plumblog_auth::password::{STRETCHED_LEN, hash_password};
use plumblog_auth::setup_secret::{self, Weakness};
use plumblog_auth::{Crypto, base64url, constant_time_eq};
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{NewUser, SetupStore, UserStore};
use plumblog_syslog::EventKind;

use super::{code_failed, password_proof, sign_in, site_id};
use crate::api::body::quote;
use crate::api::limit::{self, Attempt, Keys};
use crate::api::site::{LOCAL_HOSTS, parse};
use crate::api::{Ctx, Principal, Reply};

/// The Worker secret the button's form sets.
pub const SETUP_SECRET: &str = "SETUP_SECRET";

/// What [`claim`] needs from the setup request, already checked by the caller.
pub(super) struct Claim<'a> {
    /// SHA-256 hex of the code the request sent.
    pub code_hash: &'a str,
    /// The new owner, without a password hash: it is made only once the secret matched, so a
    /// wrong guess costs no PBKDF2.
    pub user: NewUser,
    pub stretched: &'a [u8; STRETCHED_LEN],
    pub attempt: &'a Attempt,
    pub keys: &'a Keys,
}

/// The site's origin as the first owner reached it: `https://` and the request's host (and
/// port). Plain `http` stays only for a local host, as `site::parse` allows it, so a local
/// test site keeps working. Only ever written by the claim that creates the first owner,
/// never over a stored one.
fn origin_for(request_origin: &str) -> Option<String> {
    let (scheme, host) = request_origin.split_once("://")?;
    let name = host.rsplit_once(':').map_or(host, |(n, _)| n);
    let scheme = if scheme == "http" && LOCAL_HOSTS.contains(&name) {
        "http"
    } else {
        "https"
    };
    let origin = format!("{scheme}://{host}");
    // Only a canonical origin is stored: what the site reads back must parse.
    parse(&origin).ok().map(|s| s.origin)
}

fn origin_of_request(ctx: &Ctx) -> Result<String> {
    origin_for(&ctx.request_origin).ok_or_else(|| {
        Error::new(
            ErrorCode::Internal,
            format!(
                "request origin {:?} gives no site origin; no owner was created",
                ctx.request_origin
            ),
        )
    })
}

/// Why a weak secret was refused, for the log (never the secret).
fn weakness_text(w: Weakness) -> &'static str {
    match w {
        Weakness::TooShort => "fewer than 20 characters",
        Weakness::TooFewDistinct => "fewer than 8 different characters",
        Weakness::Pattern => "mostly a common word, a sequence or a repeat",
    }
}

/// The first owner from `SETUP_SECRET`, or `None` when this path does not apply (no secret
/// set, or a user exists): the caller then refuses as for a wrong code. A weak secret refuses
/// every attempt with `setup.secret_weak`, whatever was sent, so it can never be guessed.
/// A wrong secret is `None` too, counted by the caller like a wrong code.
pub(super) async fn claim(ctx: &Ctx, p: &Principal, c: Claim<'_>) -> Result<Option<Reply>> {
    let Some(secret) = crate::generated_keys::secret(&ctx.env, SETUP_SECRET) else {
        return Ok(None);
    };
    // Closed for good once any user exists: the store's guard says so again atomically.
    if !ctx.store.setup_open().await? {
        return Ok(None);
    }
    if let Some(w) = setup_secret::weakness(&secret) {
        worker::console_error!(
            "[{}] setup.secret_weak: {SETUP_SECRET} refused ({}); set a stronger one in the Cloudflare dashboard",
            ctx.request_id.as_str(),
            weakness_text(w)
        );
        // Not a guess: the refusal is the same whatever was sent, so it tells nothing of the
        // secret. Give the attempt back, or an owner retrying while they fix the secret in the
        // dashboard would lock their own address out.
        limit::succeeded(ctx, c.keys).await?;
        return Err(Error::new(
            ErrorCode::SetupSecretWeak,
            "SETUP_SECRET is too weak: no owner can be created with it",
        ));
    }
    // Hashes of equal length, compared in constant time: the time says nothing of the secret.
    let want = base64url::hex(&ctx.crypto.sha256(secret.as_bytes()).await?);
    if !constant_time_eq(want.as_bytes(), c.code_hash.as_bytes()) {
        return Ok(None);
    }
    let origin = quote(&origin_of_request(ctx)?);
    let user = NewUser {
        password_hash: Some(hash_password(&ctx.crypto, c.stretched).await?),
        ..c.user
    };
    let id = match ctx
        .store
        .create_first_owner_by_secret(user, &origin, ctx.now)
        .await
    {
        // Another claim won the race.
        Err(e) if e.code == ErrorCode::SetupInvalid => {
            code_failed(ctx, c.attempt, "setup secret").await?;
            return Err(e);
        }
        other => other?,
    };
    limit::succeeded(ctx, c.keys).await?;
    site_id(ctx).await?;
    ctx.syslog(
        ctx.event(EventKind::UserCreated, Some(id))
            .subject("setup: first owner (setup secret)"),
    )
    .await;
    let user = ctx.store.get_user(id).await?;
    let proof = password_proof(&user)?;
    sign_in(ctx, p, &user, proof, 201, "setup").await.map(Some)
}

#[cfg(test)]
mod tests {
    use super::origin_for;

    #[test]
    fn the_origin_is_https_and_the_request_host() {
        for (from, want) in [
            ("https://blog.example", Some("https://blog.example")),
            ("http://blog.example", Some("https://blog.example")),
            (
                "http://plumblog.someone.workers.dev",
                Some("https://plumblog.someone.workers.dev"),
            ),
            (
                "https://blog.example:8443",
                Some("https://blog.example:8443"),
            ),
            ("http://127.0.0.1:8787", Some("http://127.0.0.1:8787")),
            ("http://localhost:8787", Some("http://localhost:8787")),
            ("null", None),
            ("https://", None),
        ] {
            assert_eq!(origin_for(from).as_deref(), want, "{from}");
        }
    }
}
