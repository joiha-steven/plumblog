//! Calls to the Workers Rate Limiting bindings (`plumblog_model::api::RateLimit`,
//! docs/ARCHITECTURE.md, Rate limits). Through `js_sys::Reflect` rather than
//! `Env::rate_limiter`, whose constructor-name check would turn a runtime that names the class
//! differently into "missing". Every failure allows the call: a missing binding (an older
//! deploy, `blog theme dev`, a plan without the feature) warns once per isolate and binding,
//! a `limit()` that throws or answers oddly is logged on each call.

use std::sync::atomic::{AtomicBool, Ordering};

use plumblog_model::api::{RateLimit, SEARCH_LIMIT_BINDING, WRITE_LIMIT_BINDING};
use worker::Env;
use worker::js_sys::{Function, Object, Promise, Reflect};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::wasm_bindgen_futures::JsFuture;

static SEARCH_WARNED: AtomicBool = AtomicBool::new(false);
static WRITE_WARNED: AtomicBool = AtomicBool::new(false);
static OTHER_WARNED: AtomicBool = AtomicBool::new(false);

fn warned(limit: RateLimit) -> &'static AtomicBool {
    if limit.binding == SEARCH_LIMIT_BINDING {
        &SEARCH_WARNED
    } else if limit.binding == WRITE_LIMIT_BINDING {
        &WRITE_WARNED
    } else {
        &OTHER_WARNED
    }
}

/// Whether `limit` lets one more call under `key` through: its first key, else (on a plan with
/// more than the binding declares) one of the others. `rid` names the request in the log lines.
pub async fn allows(env: &Env, limit: RateLimit, key: &str, rid: &str) -> bool {
    allows_first(env, limit, key, rid).await || allows_over(env, limit, key, rid).await
}

/// The caller's other keys (`RateLimit::buckets`), asked once its first one is full; `false`
/// when the plan has none.
pub async fn allows_over(env: &Env, limit: RateLimit, key: &str, rid: &str) -> bool {
    for bucket in 2..=limit.buckets() {
        if allows_first(env, limit, &format!("{key}#{bucket}"), rid).await {
            return true;
        }
    }
    false
}

/// The caller's first key alone. `false` only when the binding answered `success: false`.
pub async fn allows_first(env: &Env, limit: RateLimit, key: &str, rid: &str) -> bool {
    let binding =
        Reflect::get(env, &JsValue::from_str(limit.binding)).unwrap_or(JsValue::UNDEFINED);
    if binding.is_undefined() || binding.is_null() {
        if !warned(limit).swap(true, Ordering::Relaxed) {
            worker::console_warn!(
                "[{rid}] rate limit binding {} is missing: not limiting (warned once per isolate)",
                limit.binding
            );
        }
        return true;
    }
    match call(&binding, key).await {
        Ok(allowed) => allowed,
        Err(why) => {
            worker::console_error!(
                "[{rid}] rate limit {} failed, allowing: {why}",
                limit.binding
            );
            true
        }
    }
}

async fn call(binding: &JsValue, key: &str) -> Result<bool, String> {
    let f = Reflect::get(binding, &JsValue::from_str("limit"))
        .map_err(|e| format!("{e:?}"))?
        .dyn_into::<Function>()
        .map_err(|_| "limit is not a function".to_owned())?;
    let arg = Object::new();
    Reflect::set(&arg, &JsValue::from_str("key"), &JsValue::from_str(key))
        .map_err(|e| format!("{e:?}"))?;
    let promise = f
        .call1(binding, &arg)
        .map_err(|e| format!("limit threw: {e:?}"))?
        .dyn_into::<Promise>()
        .map_err(|_| "limit did not return a promise".to_owned())?;
    let outcome = JsFuture::from(promise)
        .await
        .map_err(|e| format!("limit rejected: {e:?}"))?;
    Reflect::get(&outcome, &JsValue::from_str("success"))
        .ok()
        .and_then(|v| v.as_bool())
        .ok_or_else(|| "answer has no boolean success".to_owned())
}

/// The search key of a client: `search:` and the hex SHA-256 of its address prefix
/// (`plumblog_auth::ratelimit::ip_key`: IPv4 /32, IPv6 /64), so no address is kept or logged
/// and one IPv6 holder cannot rotate through its /64. `prefix_hash` is that hash.
pub fn search_key(prefix_hash: &str) -> String {
    format!("search:{prefix_hash}")
}

/// The write key of a user, shared by all its tokens and sessions: a signed-in writer can mint
/// tokens at no cost, so a count per token would be no limit. Ids are no secret, so they are
/// not hashed.
pub fn write_key(user_id: i64) -> String {
    format!("write:user:{user_id}")
}

/// The read key of a user's API tokens (REST and MCP reads): a leaked read token must not read
/// everything at Cloudflare's request rate. One count for all the user's tokens, kept apart
/// from [`write_key`] so reads never use up the writes.
pub fn read_key(user_id: i64) -> String {
    format!("read:user:{user_id}")
}

#[cfg(test)]
mod tests {
    use super::{read_key, search_key, write_key};
    use plumblog_auth::ratelimit::ip_key;

    #[test]
    fn keys_have_their_namespace() {
        assert_eq!(write_key(3), "write:user:3");
        assert_eq!(read_key(3), "read:user:3");
        assert_eq!(search_key("ab12"), "search:ab12");
    }

    /// What gets hashed: IPv4 by the full address, IPv6 by its /64.
    #[test]
    fn search_keys_group_ipv6_by_64() {
        assert_eq!(ip_key("203.0.113.7").unwrap(), "ip:203.0.113.7");
        assert_ne!(
            ip_key("203.0.113.7").unwrap(),
            ip_key("203.0.113.8").unwrap()
        );
        assert_eq!(
            ip_key("2001:db8:1:2::1").unwrap(),
            ip_key("2001:db8:1:2:ffff::9").unwrap()
        );
        assert_ne!(
            ip_key("2001:db8:1:2::1").unwrap(),
            ip_key("2001:db8:1:3::1").unwrap()
        );
    }
}
