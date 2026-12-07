//! `PUT /api/v1/update/token`: remember the owner's Cloudflare token as the Worker secret
//! `UPDATE_TOKEN`, or forget it. Storing a secret deploys the running version again, so it is
//! refused while an update runs. The token is checked against this account and script before
//! it is stored, and never logged or answered.

use plumblog_release::update::Code;

use super::cloudflare::{self, Api, CfError, TOKEN_SECRET};
use super::config;
use super::state;
use super::status::var;
use crate::api::Ctx;

/// A refused updater request: the HTTP status and the contract's code (answered as
/// `update.<code>`), with technical, token-free detail for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub status: u16,
    pub code: String,
    pub detail: String,
}

impl Refused {
    #[must_use]
    pub fn new(status: u16, code: Code, detail: impl Into<String>) -> Self {
        Self::named(status, &code_name(code), detail)
    }

    /// A code outside [`Code`] (`needs_deploy`, `token_invalid`...).
    #[must_use]
    pub fn named(status: u16, code: &str, detail: impl Into<String>) -> Self {
        Self {
            status,
            code: format!("update.{code}"),
            detail: detail.into(),
        }
    }

    #[must_use]
    pub fn cloudflare(e: &CfError) -> Self {
        let status = match e {
            CfError::Rejected(_) | CfError::Mismatch(_) => 400,
            CfError::Failed(_) => 502,
        };
        Self::new(status, e.code(), e.detail())
    }
}

/// `token_missing`, as the contract spells it.
#[must_use]
pub fn code_name(code: Code) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Remembers (`token` required) or forgets the token; the new `remember_token`.
///
/// # Errors
/// [`Refused`]: an update running, no account bindings, no token, or Cloudflare refusing.
pub async fn put(ctx: &Ctx, token: Option<&str>, remember: bool) -> Result<bool, Refused> {
    let env = &ctx.env;
    let bucket = env
        .bucket("MEDIA")
        .map_err(|e| Refused::named(500, "state_unreadable", e.to_string()))?;
    let run = state::load(&bucket)
        .await
        .map_err(|e| Refused::named(500, "state_unreadable", e))?;
    if run.is_some_and(|(r, _)| r.busy()) {
        return Err(Refused::new(409, Code::RunBusy, "a run is going"));
    }
    let site = cloudflare::site(env)
        .ok_or_else(|| Refused::named(409, "needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME"))?;
    let base = config::bases(|n| var(env, n)).cloudflare;
    let token = token.map(str::trim).filter(|t| !t.is_empty());
    if let Some(t) = token
        && !cloudflare::token_shaped(t)
    {
        return Err(Refused::named(400, "token_invalid", "not a token's shape"));
    }
    if remember {
        let t =
            token.ok_or_else(|| Refused::new(400, Code::TokenMissing, "remember without token"))?;
        let api = Api {
            base: &base,
            site: &site,
            token: t,
        };
        api.check().await.map_err(|e| Refused::cloudflare(&e))?;
        api.put_secret(TOKEN_SECRET, t)
            .await
            .map_err(|e| Refused::cloudflare(&e))?;
        return Ok(true);
    }
    let stored = env
        .secret(TOKEN_SECRET)
        .ok()
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty());
    let Some(stored) = stored else {
        // Nothing stored: nothing to delete.
        return Ok(false);
    };
    let t = token.unwrap_or_else(|| stored.trim());
    let api = Api {
        base: &base,
        site: &site,
        token: t,
    };
    api.delete_secret(TOKEN_SECRET)
        .await
        .map_err(|e| Refused::cloudflare(&e))?;
    Ok(false)
}
