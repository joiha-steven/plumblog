//! Keys the Worker makes for itself when a Worker secret is missing
//! (docs/decisions/2026-12-08-first-run-setup.md). A `blog setup` site has the secrets, and
//! then D1 is never read or written for them. A Deploy to Cloudflare install has none: each key
//! is made on first need into `generated_keys` (insert-if-absent, then read back, so two first
//! requests end with one key) and read from there until `blog setup` or `blog deploy` sets it as
//! the real secret, with the same value. The row stays at least ten minutes longer, for isolates
//! of the version from before the secret; a later run of either deletes it, only when it knows
//! the row still holds the value it set.

use std::cell::RefCell;

use plumblog_model::Result;
use plumblog_store::GeneratedKeyStore;
use plumblog_webhook::SealKey;
use worker::Env;

use crate::d1::D1Store;
use crate::webhooks::crypto::WebCrypto;

pub const WEBHOOK_KEY: &str = crate::webhooks::KEY_VAR;

thread_local! {
    /// Keys read from D1 in this isolate. A row only goes away after `blog deploy` put the
    /// same value as the secret, and a secret change starts new isolates, so it never goes
    /// stale where it matters.
    static READ: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
}

fn cached(name: &str) -> Option<String> {
    READ.with(|r| {
        r.borrow()
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.clone())
    })
}

thread_local! {
    /// Names read from D1 and found missing, for [`stored_if_any`] only.
    static ABSENT: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

fn remember(name: &'static str, value: &str) {
    READ.with(|r| r.borrow_mut().push((name, value.to_owned())));
}

/// The Worker secret `name`, unless it is missing or blank (a blank secret is no secret).
#[must_use]
pub fn secret(env: &Env, name: &str) -> Option<String> {
    env.secret(name)
        .ok()
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
}

/// The key stored under `name`, without making one.
///
/// # Errors
/// A D1 read.
pub async fn stored(store: &D1Store, name: &'static str) -> Result<Option<String>> {
    if let Some(v) = cached(name) {
        return Ok(Some(v));
    }
    let v = store.generated_key(name).await?;
    if let Some(v) = &v {
        remember(name, v);
    }
    Ok(v)
}

/// [`stored`], and "none" kept for the isolate: one D1 read per isolate. Only for a name whose
/// row cannot appear while this isolate lives: `LIMIT_KEY` behind a `WEBHOOK_KEY` secret (the
/// Worker makes the row only when both secrets are missing, and a secret change starts new
/// isolates).
///
/// # Errors
/// A D1 read.
pub async fn stored_if_any(store: &D1Store, name: &'static str) -> Result<Option<String>> {
    if ABSENT.with(|a| a.borrow().contains(&name)) {
        return Ok(None);
    }
    let v = stored(store, name).await?;
    if v.is_none() {
        ABSENT.with(|a| a.borrow_mut().push(name));
    }
    Ok(v)
}

/// The key stored under `name`, made with `make` and stored first when there is none.
///
/// # Errors
/// A D1 read or write, or `make`.
pub async fn stored_or_new(
    store: &D1Store,
    name: &'static str,
    now: i64,
    rid: &str,
    make: impl FnOnce() -> Result<String>,
) -> Result<String> {
    if let Some(v) = stored(store, name).await? {
        return Ok(v);
    }
    let fresh = make()?;
    let v = store.ensure_generated_key(name, &fresh, now).await?;
    if v == fresh {
        // Never the value: only that the site now depends on a key that `blog deploy` moves.
        worker::console_log!(
            "[{rid}] {name} is not a Worker secret: made one in D1 (generated_keys); `blog deploy` turns it into the secret"
        );
    }
    remember(name, &v);
    Ok(v)
}

/// `WEBHOOK_KEY` for sealing a new webhook secret: the Worker secret, else the generated key
/// (made now if missing).
///
/// # Errors
/// D1 or the platform's randomness.
pub async fn webhook_key(env: &Env, store: &D1Store, now: i64, rid: &str) -> Result<String> {
    if let Some(v) = secret(env, WEBHOOK_KEY) {
        return Ok(v);
    }
    stored_or_new(store, WEBHOOK_KEY, now, rid, || {
        SealKey::new_text(&WebCrypto)
    })
    .await
}

/// `WEBHOOK_KEY` for opening stored secrets (delivery): never makes one, since a site with no
/// key has nothing sealed. A D1 failure is logged and reads as no key, which the caller
/// already reports as `webhook.key_invalid`.
pub async fn webhook_key_for_delivery(env: &Env, store: &D1Store, rid: &str) -> Option<String> {
    if let Some(v) = secret(env, WEBHOOK_KEY) {
        return Some(v);
    }
    match stored(store, WEBHOOK_KEY).await {
        Ok(v) => v,
        Err(e) => {
            worker::console_error!("[{rid}] reading the generated {WEBHOOK_KEY} failed: {e}");
            None
        }
    }
}
