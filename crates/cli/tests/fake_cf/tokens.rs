//! Account API tokens: permission groups, list, get one and delete (the narrow tokens `blog`
//! minted before the one token; tests put them in `State::made`).

use super::{Owner, Recorded, State, Token, err, ok, paged};
use serde_json::{Value, json};

/// `(group id, group name, dashboard label)`.
const GROUPS: &[(&str, &str, &str)] = &[
    (
        "g-analytics",
        "Account Analytics Read",
        "Account | Account Analytics | Read",
    ),
    (
        "g-scripts",
        "Workers Scripts Write",
        "Account | Workers Scripts | Edit",
    ),
    ("g-d1", "D1 Write", "Account | D1 | Edit"),
];

/// The id `verify` answers for the calling token.
const OWN: &str = "t1";

/// Cloudflare's "Account API Tokens Write" and "Read" groups (the real ids).
const WRITE: &str = "5bc3f8b21c554832afc660159ab75fa4";
const READ: &str = "eb56a6953c034b9d97dd838155666f06";

/// The calling token as Cloudflare answers for it, on the account `acc1`.
fn own(token: &Token) -> Value {
    let group = |label: &str, id: &str, name: &str| {
        token
            .permissions
            .contains(&label)
            .then(|| json!({"id": id, "name": name}))
    };
    let groups: Vec<Value> = [
        group(
            "Account | Account API Tokens | Edit",
            WRITE,
            "Account API Tokens Write",
        ),
        group(
            "Account | Account API Tokens | Read",
            READ,
            "Account API Tokens Read",
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    json!({"id": OWN, "status": "active", "policies": [{
        "effect": "allow",
        "resources": {"com.cloudflare.api.account.acc1": "*"},
        "permission_groups": groups,
    }]})
}

/// `/user/tokens/{id}`: a user token reads itself only with the user-level permission.
pub(super) fn user_get(id: &str, token: &Token) -> (u16, Value) {
    if token.owner != Owner::User || !token.permissions.contains(&"User | API Tokens | Read") {
        return err(403, 9109, "Unauthorized to access requested resource");
    }
    if id == OWN {
        ok(&own(token))
    } else {
        err(404, 1003, "token not found")
    }
}

/// A token minted before the one token.
#[derive(Clone, Debug)]
pub struct Made {
    pub id: String,
    pub name: String,
    pub value: String,
}

pub(super) fn route(st: &mut State, req: &Recorded, segs: &[&str], token: &Token) -> (u16, Value) {
    let has = |label: &str| token.permissions.contains(&label);
    let may = has("Account | Account API Tokens | Edit")
        || req.method == "GET" && has("Account | Account API Tokens | Read");
    if !may {
        return err(403, 9109, "Unauthorized to access requested resource");
    }
    match (req.method.as_str(), segs) {
        ("GET", ["accounts", _, "tokens", "permission_groups"]) => {
            let list: Vec<Value> = GROUPS
                .iter()
                .map(|(id, name, _)| json!({"id": id, "name": name}))
                .collect();
            ok(&json!(list))
        }
        ("GET", ["accounts", _, "tokens"]) => {
            let list: Vec<Value> = st
                .made
                .iter()
                .map(|t| json!({"id": t.id, "name": t.name}))
                .collect();
            paged(&list, &req.query)
        }
        ("GET", ["accounts", _, "tokens", id]) => match st.made.iter().find(|t| t.id == *id) {
            Some(t) => ok(&json!({"id": t.id, "name": t.name, "status": "active"})),
            // An account reads its own tokens; a user token is not one of them.
            None if *id == OWN && matches!(token.owner, Owner::Account(_)) => ok(&own(token)),
            None => err(404, 1003, "token not found"),
        },
        ("DELETE", ["accounts", _, "tokens", id]) => {
            let Some(at) = st.made.iter().position(|t| t.id == *id) else {
                return err(404, 1003, "token not found");
            };
            let gone = st.made.remove(at);
            st.tokens.remove(&gone.value);
            ok(&json!({"id": gone.id}))
        }
        _ => err(404, 7003, "Could not route to this path"),
    }
}
