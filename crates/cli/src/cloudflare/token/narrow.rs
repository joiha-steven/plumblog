//! Narrow tokens made with the owner's token, so the blog never holds the owner's own
//! (decision 2026-12-14-one-token). Account-owned, scoped to the site's account only.

use super::{ApiToken, scrub};
use crate::cloudflare::{ApiError, Call, Client, Endpoint};
use serde::Deserialize;
use serde_json::json;

/// Cloudflare's largest page of the token list.
const PER_PAGE: u32 = 50;

/// A token just made: its id, and the value Cloudflare shows only once.
pub struct Minted {
    pub id: String,
    pub value: ApiToken,
}

#[derive(Deserialize)]
struct Named {
    id: String,
    name: String,
    #[serde(default)]
    status: Option<String>,
}

#[derive(Deserialize)]
struct Created {
    id: String,
    value: String,
}

/// Makes a token named `name` that holds `groups` (permission group names) on `account`.
///
/// # Errors
/// The API's; `Malformed` if a group is not listed or the reply holds no usable value.
pub fn mint(
    client: &Client,
    account: &str,
    name: &str,
    groups: &[&str],
) -> Result<Minted, ApiError> {
    let listed: Vec<Named> = client.call_as(&Call::new(Endpoint::TokenGroups))?;
    let ids = groups
        .iter()
        .map(|g| {
            listed
                .iter()
                .find(|l| l.name == *g)
                .map(|l| json!({"id": l.id}))
                .ok_or_else(|| odd(Endpoint::TokenGroups, &format!("no permission group {g:?}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let resource = format!("com.cloudflare.api.account.{account}");
    let body = json!({"name": name, "policies": [{
        "effect": "allow",
        "permission_groups": ids,
        "resources": {resource: "*"},
    }]});
    let made: Created = client.call_as(&Call::new(Endpoint::TokenCreate).json(body))?;
    let value = ApiToken::new(made.value)
        .map_err(|_| odd(Endpoint::TokenCreate, "a token value that is not ASCII"))?;
    Ok(Minted { id: made.id, value })
}

/// Whether the account still has the token `id`, switched on.
///
/// # Errors
/// The API's.
pub fn alive(client: &Client, id: &str) -> Result<bool, ApiError> {
    let listed = client.call_all(&Call::new(Endpoint::TokenList), PER_PAGE, None)?;
    Ok(listed
        .into_iter()
        .filter_map(|item| serde_json::from_value::<Named>(item).ok())
        .any(|t| t.id == id && t.status.is_none_or(|s| s == "active")))
}

/// Deletes the one token `id`.
///
/// # Errors
/// The API's.
pub fn revoke(client: &Client, id: &str) -> Result<(), ApiError> {
    client
        .call(&Call::new(Endpoint::TokenDelete).param("token_id", id.to_string()))
        .map(drop)
}

/// Deletes the account's tokens named `name`, except `keep`.
///
/// # Errors
/// The API's.
pub fn retire(client: &Client, name: &str, keep: Option<&str>) -> Result<(), ApiError> {
    let listed = client.call_all(&Call::new(Endpoint::TokenList), PER_PAGE, None)?;
    for item in listed {
        let Ok(token) = serde_json::from_value::<Named>(item) else {
            continue;
        };
        if token.name == name && Some(token.id.as_str()) != keep {
            revoke(client, &token.id)?;
        }
    }
    Ok(())
}

/// A reply that does not have what was asked for.
fn odd(endpoint: Endpoint, detail: &str) -> ApiError {
    ApiError {
        kind: crate::cloudflare::ApiErrorKind::Malformed,
        endpoint: Some(endpoint),
        ..ApiError::usage(None, scrub(detail, &[]))
    }
}
