//! Demo mode (docs/decisions/2026-12-06-demo-mode.md): a public site whose admin anyone may
//! open and nobody may change. Set once as the Worker secret `DEMO_MODE` = `1` (a secret
//! binding survives `blog deploy`; a plain variable is dropped by the next deploy, which
//! re-sends only its own bindings). While it is on, the account with the writer login
//! [`LOGIN`] is the demo role: its requests read as an owner's and are refused on every
//! write by [`refuses`], one check in the router ahead of every route. The answers of the few
//! routes that hold a site's secrets are rewritten with sample values on the way out
//! ([`scrub`]), so a real value never leaves the Worker. Without the flag nothing here acts.

use plumblog_model::{ErrorCode, Role};
use plumblog_store::User;
use worker::{Env, Method};

use super::Reply;

/// The one login that is the demo role while `DEMO_MODE` is on. Its password is published, so
/// the account is a writer in D1 (it can never hold an owner's powers on its own).
pub const LOGIN: &str = "demo";

/// What a secret URL, key or option value reads as in a demo answer.
pub const SAMPLE_TEXT: &str = "sample-value";
pub const SAMPLE_URL: &str = "https://example.com/hooks/sample";
/// Cloudflare's published always-passes Turnstile test key: public, and not this site's.
pub const SAMPLE_TURNSTILE: &str = "1x00000000000000000000AA";

/// Writes the demo role may still make: sign in as someone else, sign out, and the editor's
/// preview (it renders unsaved text and stores nothing).
pub const ALLOWED_WRITES: &[(&str, &str)] = &[
    ("POST", "/api/auth/login"),
    // The code step of a password sign-in: signing in, like the line above.
    ("POST", "/api/auth/login/two-step"),
    ("POST", "/api/auth/logout"),
    ("POST", "/api/preview"),
];

/// True when `DEMO_MODE` is set to `1` (a secret or a variable).
#[must_use]
pub fn enabled(env: &Env) -> bool {
    env.secret("DEMO_MODE")
        .map(|v| v.to_string())
        .or_else(|_| env.var("DEMO_MODE").map(|v| v.to_string()))
        .is_ok_and(|v| v.trim() == "1")
}

/// The password the sign-in page publishes: the Worker secret `DEMO_PASSWORD`, only while
/// [`enabled`]. It is the demo account's ordinary password; setting it here only shows it.
#[must_use]
pub fn published_password(env: &Env) -> Option<String> {
    if !enabled(env) {
        return None;
    }
    env.secret("DEMO_PASSWORD")
        .map(|v| v.to_string())
        .or_else(|_| env.var("DEMO_PASSWORD").map(|v| v.to_string()))
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Whether `user` is the demo account: the writer whose login is [`LOGIN`]. Reserved in both
/// modes: with the flag off no session or sign-in works for it, and with it on or off no API
/// token of it does (`principal.rs`), so the published password opens nothing but the demo.
#[must_use]
pub fn is_login(user: &User) -> bool {
    user.role == Role::Writer && user.login.eq_ignore_ascii_case(LOGIN)
}

/// The user as this request sees them, and whether it is the demo role: with the flag on, the
/// writer `demo` reads as an owner; every other user is untouched.
#[must_use]
pub fn elevate(on: bool, mut user: User) -> (User, bool) {
    let demo = on && is_login(&user);
    if demo {
        user.role = Role::Owner;
    }
    (user, demo)
}

/// Whether the demo role is refused this request: every method that is not a read, but the
/// [`ALLOWED_WRITES`]. One rule for every route, so a route added later is refused with no
/// change here (`demo_refuses_every_write_in_the_table` walks the write table).
#[must_use]
pub fn refuses(method: &Method, path: &str) -> bool {
    if matches!(method, Method::Get | Method::Head) {
        return false;
    }
    let m = method.as_ref();
    !ALLOWED_WRITES
        .iter()
        .any(|(am, ap)| *am == m && *ap == path)
}

/// The router's one check: `Err(demo.read_only)` for a demo request that writes.
///
/// # Errors
///
/// [`ErrorCode::DemoReadOnly`] when `demo` and [`refuses`].
pub fn guard(demo: bool, method: &Method, path: &str) -> plumblog_model::Result<()> {
    if demo && refuses(method, path) {
        return Err(plumblog_model::Error::new(
            ErrorCode::DemoReadOnly,
            format!("demo account: {} {path} refused", method.as_ref()),
        ));
    }
    Ok(())
}

fn secretish(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    [
        "secret",
        "token",
        "password",
        "api_key",
        "apikey",
        "turnstile",
        "credential",
    ]
    .iter()
    .any(|w| k.contains(w))
        || k.ends_with("_key")
}

fn sample_all(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::String(s) if !s.is_empty() => SAMPLE_TEXT.clone_into(s),
        serde_json::Value::Array(a) => a.iter_mut().for_each(sample_all),
        serde_json::Value::Object(o) => o.values_mut().for_each(sample_all),
        _ => {}
    }
}

fn rewrite(body: &str, f: impl FnOnce(&mut serde_json::Value)) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(body).ok()?;
    f(&mut v);
    serde_json::to_string(&v).ok()
}

/// A demo answer to a read of `path` with its secrets replaced by samples. Only the routes
/// that can hold one are rewritten: site settings (any key named like a secret), webhooks
/// (the URL is the secret of a chat webhook) and plugin and theme options (the same table; a plugin keeps its keys
/// there, under any name, so every text value of plugin and theme options reads as a sample). A body that does not parse
/// is dropped, never passed on.
#[must_use]
pub fn scrub(demo: bool, method: &Method, path: &str, mut reply: Reply) -> Reply {
    if !demo || *method != Method::Get {
        return reply;
    }
    let Some(body) = reply.body.as_deref() else {
        return reply;
    };
    let rewritten = if path == "/api/v1/settings" {
        Some(rewrite(body, |v| {
            let Some(map) = v.get_mut("settings").and_then(|s| s.as_object_mut()) else {
                return;
            };
            for (k, val) in map.iter_mut() {
                if k == "turnstile_site_key" {
                    *val = SAMPLE_TURNSTILE.into();
                } else if secretish(k) {
                    sample_all(val);
                }
            }
        }))
    } else if path == "/api/v1/webhooks" {
        Some(rewrite(body, |v| {
            let Some(items) = v.get_mut("webhooks").and_then(|w| w.as_array_mut()) else {
                return;
            };
            for w in items {
                w["url"] = SAMPLE_URL.into();
                if let Some(d) = w.get_mut("last_delivery").and_then(|d| d.as_object_mut()) {
                    d.insert("error".into(), serde_json::Value::Null);
                }
            }
        }))
    } else if (path.starts_with("/api/v1/plugins/") || path.starts_with("/api/v1/themes/"))
        && path.ends_with("/options")
    {
        Some(rewrite(body, |v| {
            if let Some(o) = v.get_mut("options") {
                sample_all(o);
            }
        }))
    } else {
        None
    };
    if let Some(done) = rewritten {
        reply.body = Some(done.unwrap_or_else(|| "{}".to_owned()));
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writes::all_writes;

    #[test]
    fn demo_refuses_every_write_in_the_table() {
        let mut seen = 0;
        for (method, path) in all_writes() {
            let m = Method::from(method.clone());
            let allowed = ALLOWED_WRITES
                .iter()
                .any(|(am, ap)| *am == method && *ap == path);
            assert_eq!(!refuses(&m, &path), allowed, "{method} {path}");
            seen += 1;
        }
        assert!(seen > 40, "the write table shrank to {seen}");
        // The allow list names real routes, so a rename cannot leave a stale hole.
        for (am, ap) in ALLOWED_WRITES {
            assert!(
                all_writes().iter().any(|(m, p)| m == am && p == ap) || *ap == "/api/preview",
                "{am} {ap}"
            );
        }
    }

    #[test]
    fn reads_pass_and_odd_methods_are_refused() {
        assert!(!refuses(&Method::Get, "/api/v1/posts"));
        assert!(!refuses(&Method::Head, "/api/v1/posts"));
        for m in [
            Method::Post,
            Method::Put,
            Method::Patch,
            Method::Delete,
            Method::Options,
        ] {
            assert!(refuses(&m, "/api/v1/posts"), "{m:?}");
        }
        assert!(refuses(&Method::Post, "/api/auth/tokens"));
        assert!(refuses(&Method::Post, "/mcp"));
    }

    fn reply(body: &str) -> Reply {
        Reply::json(200, body.to_owned())
    }

    #[test]
    fn scrub_replaces_secrets_only() {
        let r = scrub(
            true,
            &Method::Get,
            "/api/v1/settings",
            reply(
                r#"{"settings":{"site_title":"Mine","turnstile_site_key":"0xREAL","x_api_key":"k"},"plans":{}}"#,
            ),
        );
        let b = r.body.unwrap();
        assert!(
            b.contains("Mine") && !b.contains("0xREAL") && !b.contains("\"k\""),
            "{b}"
        );
        let r = scrub(
            true,
            &Method::Get,
            "/api/v1/webhooks",
            reply(
                r#"{"webhooks":[{"id":1,"url":"https://hooks.example.net/REAL","last_delivery":{"error":"POST https://hooks.example.net/REAL failed"}}]}"#,
            ),
        );
        assert!(!r.body.unwrap().contains("REAL"));
        let r = scrub(
            true,
            &Method::Get,
            "/api/v1/plugins/stats/options",
            reply(r#"{"options":{"token":"REAL","on":true,"n":3}}"#),
        );
        let b = r.body.unwrap();
        assert!(
            !b.contains("REAL") && b.contains("true") && b.contains('3'),
            "{b}"
        );
    }

    #[test]
    fn elevate_needs_the_flag_the_login_and_a_writer() {
        let user = |login: &str, role| User {
            id: plumblog_model::UserId(1),
            login: login.into(),
            slug: login.into(),
            display_name: String::new(),
            bio: String::new(),
            role,
            password_hash: None,
            disabled_at: None,
            created_at: 0,
            updated_at: 0,
        };
        assert!(is_login(&user("Demo", Role::Writer)));
        assert!(!is_login(&user("demo", Role::Owner)));
        assert!(!is_login(&user("anna", Role::Writer)));
        assert!(elevate(true, user("demo", Role::Writer)).1);
        assert_eq!(
            elevate(true, user("Demo", Role::Writer)).0.role,
            Role::Owner
        );
        assert!(!elevate(false, user("demo", Role::Writer)).1);
        assert!(!elevate(true, user("anna", Role::Writer)).1);
        assert!(!elevate(true, user("demo", Role::Owner)).1);
    }
}
