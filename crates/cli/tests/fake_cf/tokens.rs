//! Account API tokens: permission groups, list, create and delete. A made token works on the
//! rest of the fake with exactly the permissions of its groups.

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

/// A token made through the API.
#[derive(Clone, Debug)]
pub struct Made {
    pub id: String,
    pub name: String,
    pub value: String,
    pub groups: Vec<&'static str>,
    pub resources: Value,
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
        ("POST", ["accounts", account, "tokens"]) => create(st, req, account),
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

fn create(st: &mut State, req: &Recorded, account: &str) -> (u16, Value) {
    let body: Value = serde_json::from_str(&req.body).unwrap_or_default();
    let policy = &body["policies"][0];
    let (Some(name), Some(ids)) = (
        body["name"].as_str(),
        policy["permission_groups"].as_array(),
    ) else {
        return err(400, 1001, "name and policies are required");
    };
    let groups: Vec<_> = ids
        .iter()
        .filter_map(|g| GROUPS.iter().find(|(id, ..)| g["id"] == *id))
        .collect();
    if policy["effect"] != "allow" || groups.is_empty() || groups.len() != ids.len() {
        return err(400, 1001, "bad policy");
    }
    st.next_token += 1;
    let made = Made {
        id: format!("tid-{}", st.next_token),
        name: name.to_string(),
        value: format!("minted_{}_SECRETvalue0123456789", st.next_token),
        groups: groups.iter().map(|(_, name, _)| *name).collect(),
        resources: policy["resources"].clone(),
    };
    let mut token = Token::user(&groups.iter().map(|g| g.2).collect::<Vec<_>>());
    token.owner = Owner::Account(account.to_string());
    st.tokens.insert(made.value.clone(), token);
    let reply = json!({"id": made.id, "name": made.name, "value": made.value});
    st.made.push(made);
    ok(&reply)
}
