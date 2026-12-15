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

/// Cloudflare's permission group "Account API Tokens Write"; its id is the same on every account.
const TOKENS_WRITE: &str = "5bc3f8b21c554832afc660159ab75fa4";

/// Whether a token may revoke the account's tokens, as the cron must to retire the old updater.
#[derive(Debug)]
pub enum Revoke {
    /// Its own policies allow it.
    Yes,
    /// Its policies were read (or the account refused it any token) and do not.
    No,
    /// `blog` could not tell: a token that may not read its own policies (a user token without
    /// the user-level "API Tokens Read" is the common one, and the cron may still revoke with
    /// it), or an answer that was no answer. Holds that answer, if there was one.
    Unknown(Option<ApiError>),
}

/// Whether the policies of the client's own token `own` let it revoke tokens of `account` (#923).
/// A user token is not on the account's list, so it is asked for at `/user` next. Only what the
/// policies say is a yes or a no; a policy limited by a `condition` (an IP range) is read as if it
/// had none.
#[must_use]
pub fn revokes_tokens(client: &Client, own: &str, account: &str) -> Revoke {
    let get = |endpoint| client.call(&Call::new(endpoint).param("token_id", own.to_string()));
    let token = match get(Endpoint::TokenGet) {
        Err(e) if e.status == Some(404) => match get(Endpoint::UserTokenGet) {
            Err(e) if refusal(&e) || e.status == Some(404) => return Revoke::Unknown(None),
            r => r,
        },
        r => r,
    };
    match token {
        Ok(t) if allows(&t, TOKENS_WRITE, account) => Revoke::Yes,
        Ok(_) => Revoke::No,
        Err(e) if refusal(&e) => Revoke::No,
        Err(e) => Revoke::Unknown(Some(e)),
    }
}

/// Whether `token` (as Cloudflare returns it) allows the permission group `group` on `account`
/// and no policy of it denies the same.
fn allows(token: &Value, group: &str, account: &str) -> bool {
    let covers = |resources: &Value| {
        [account, "*"].iter().any(|a| {
            let key = format!("com.cloudflare.api.account.{a}");
            resources.get(key).and_then(Value::as_str) == Some("*")
        })
    };
    let says = |effect: &str| {
        let policies = token.get("policies").and_then(Value::as_array);
        policies.into_iter().flatten().any(|p| {
            let groups = p.get("permission_groups").and_then(Value::as_array);
            p.get("effect").and_then(Value::as_str) == Some(effect)
                && p.get("resources").is_some_and(covers)
                && groups
                    .into_iter()
                    .flatten()
                    .any(|g| g.get("id").and_then(Value::as_str) == Some(group))
        })
    };
    says("allow") && !says("deny")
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

#[cfg(test)]
mod tests {
    use super::{TOKENS_WRITE, allows};
    use serde_json::{Value, json};

    fn policy(effect: &str, resources: &str) -> Value {
        json!({"effect": effect, "resources": {resources: "*"},
            "permission_groups": [{"id": TOKENS_WRITE}]})
    }

    #[test]
    fn only_an_allow_that_covers_the_account_and_no_deny_counts() {
        let may =
            |policies: Vec<Value>| allows(&json!({ "policies": policies }), TOKENS_WRITE, "acc1");
        let mine = "com.cloudflare.api.account.acc1";
        assert!(may(vec![policy("allow", mine)]));
        assert!(may(vec![policy("allow", "com.cloudflare.api.account.*")]));
        assert!(!may(vec![policy(
            "allow",
            "com.cloudflare.api.account.acc2"
        )]));
        assert!(!may(vec![policy("allow", mine), policy("deny", mine)]));
        assert!(!may(vec![]));
    }
}
