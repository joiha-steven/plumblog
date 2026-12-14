//! The one token the blog keeps, and the narrow tokens `blog` minted before it (decision
//! 2026-12-14-one-token-stored). Every call names one token id: nothing here lists or searches
//! the account's tokens.

use super::{analytics_try, refusal};
use crate::cloudflare::{ApiError, ApiErrorKind, Call, Client, Endpoint};
use serde_json::Value;

/// The value the client runs with, for the Worker secret that keeps it. Never printed.
pub(crate) fn value(client: &Client) -> &str {
    client.token().expose()
}

/// The id of the client's own token while it is active, else `None`: user tokens verify at
/// `/user`, account tokens under their account (as the Worker's `activeId` does).
///
/// # Errors
/// The API's; "cannot tell" is never "inactive".
pub fn own_id(client: &Client) -> Result<Option<String>, ApiError> {
    let reply = match client.call(&Call::new(Endpoint::UserTokenVerify)) {
        Err(e) if e.kind == ApiErrorKind::InvalidToken => {
            match client.call(&Call::new(Endpoint::AccountTokenVerify)) {
                Err(e) if e.kind == ApiErrorKind::InvalidToken => return Ok(None),
                r => r?,
            }
        }
        r => r?,
    };
    let active = reply.get("status").and_then(Value::as_str) == Some("active");
    Ok(reply
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| active && !id.is_empty())
        .map(str::to_string))
}

/// Whether the token is refused the account's D1 list, the admin's Replace's first read check.
///
/// # Errors
/// The list's other failures: "cannot tell" is never "missing".
pub fn lacks_d1(client: &Client) -> Result<bool, ApiError> {
    match client.call(&Call::new(Endpoint::D1List)) {
        Err(e) if refusal(&e) => Ok(true),
        r => r.map(|_| false),
    }
}

/// What `SHOW TABLES` on the Analytics Engine SQL API answers the token, the check the admin's
/// Replace makes while stats uses the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Analytics {
    Allowed,
    Refused,
    /// Any other failure (an outage, a timeout): "cannot tell" is never "allowed".
    Unknown,
}

/// Tries Analytics; see [`Analytics`].
#[must_use]
pub fn analytics(client: &Client) -> Analytics {
    match analytics_try(client) {
        Ok(()) => Analytics::Allowed,
        Err(e) if refusal(&e) => Analytics::Refused,
        Err(_) => Analytics::Unknown,
    }
}

/// The name of the account token `id`, read by that one id; `None` when it is gone (404).
///
/// # Errors
/// The API's.
pub fn name_of(client: &Client, id: &str) -> Result<Option<String>, ApiError> {
    let call = Call::new(Endpoint::TokenGet).param("token_id", id.to_string());
    match client.call(&call) {
        Ok(v) => Ok(Some(
            v.get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        )),
        Err(e) if e.status == Some(404) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether the client may read account tokens by id, as the Worker's cron does to retire the
/// old updater token: its own id read back. Only a refusal says no; an outage is not a refusal.
#[must_use]
pub fn reads_tokens(client: &Client, own: &str) -> bool {
    !name_of(client, own).is_err_and(|e| refusal(&e))
}

/// Deletes the one token `id`; one already gone (404) counts as deleted.
///
/// # Errors
/// The API's.
pub fn revoke(client: &Client, id: &str) -> Result<(), ApiError> {
    let call = Call::new(Endpoint::TokenDelete).param("token_id", id.to_string());
    match client.call(&call) {
        Err(e) if e.status != Some(404) => Err(e),
        _ => Ok(()),
    }
}
