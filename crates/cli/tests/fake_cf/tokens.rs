//! Account API tokens: permission groups, list, get one and delete (the narrow tokens `blog`
//! minted before the one token; tests put them in `State::made`).

use super::{Recorded, State, err, ok, paged};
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

/// A token minted before the one token.
#[derive(Clone, Debug)]
pub struct Made {
    pub id: String,
    pub name: String,
    pub value: String,
}

pub(super) fn route(
    st: &mut State,
    req: &Recorded,
    segs: &[&str],
    need: &dyn Fn(&str) -> bool,
) -> (u16, Value) {
    if !need("Account | Account API Tokens | Edit") {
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
