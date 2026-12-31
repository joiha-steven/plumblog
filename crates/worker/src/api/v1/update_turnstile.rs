//! `POST /api/v1/update/turnstile` (#954), the wasm's half: what the `update` module is told
//! (`js/update-turnstile.mjs` does the Cloudflare work) and the last write, the site key. Last on
//! purpose: until it is stored comments stay closed, so a press that stopped halfway leaves
//! nothing that looks ready, and the next press goes on from there.

use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{SettingsStore, TURNSTILE_SITE_KEY};
use worker::js_sys::{Object, Reflect};
use worker::wasm_bindgen::{JsCast, JsValue};

use crate::api::body::json_string;
use crate::api::{Ctx, Principal, Reply, site};
use crate::lazy_js;

/// The origin's host for the routes that may have to find this Worker by themselves
/// (`update-site.mjs`), empty for the rest. The bot check needs one; the token routes only look
/// there first, so an unreadable origin is logged, never a refusal.
///
/// # Errors
/// `settings.origin_missing` (or the origin's own failure) for the bot check.
pub(super) async fn host(ctx: &Ctx, route: &str) -> Result<String> {
    match route {
        "turnstile" => Ok(site::site(ctx).await?.host),
        "token" | "token_view" => Ok(match site::configured(ctx).await {
            Ok(s) => s.map(|s| s.host).unwrap_or_default(),
            Err(e) => {
                worker::console_error!("[{}] update: origin: {e}", ctx.request_id.as_str());
                String::new()
            }
        }),
        _ => Ok(String::new()),
    }
}

/// What only this route hands over, read before the press.
pub(super) struct Before {
    site_key: String,
    /// The running `TURNSTILE_SECRET`: the module compares it with the widget's, so a secret of
    /// another widget is never left beside this one's site key. Empty when there is none.
    secret: String,
}

impl Before {
    /// # Errors
    /// Storage errors pass through.
    pub(super) async fn read(ctx: &Ctx) -> Result<Self> {
        let site_key = ctx
            .store
            .get_setting(TURNSTILE_SITE_KEY)
            .await?
            .and_then(|v| json_string(&v))
            .unwrap_or_default();
        let secret = ctx
            .env
            .secret("TURNSTILE_SECRET")
            .map(|s| s.to_string())
            .unwrap_or_default();
        Ok(Self { site_key, secret })
    }

    pub(super) fn hand(&self, handed: &Object) {
        for (k, v) in [("site_key", &self.site_key), ("held_secret", &self.secret)] {
            let _ = Reflect::set(handed, &k.into(), &JsValue::from(v.as_str()));
        }
    }

    /// The module's answer, then (only after a success) the site key when it changed.
    ///
    /// # Errors
    /// The module's refusal; `internal` for an answer without a usable key; storage errors, after
    /// which another press writes the key.
    pub(super) async fn finish(
        self,
        ctx: &Ctx,
        p: &Principal,
        out: &JsValue,
        mut secrets: Vec<String>,
    ) -> Result<Reply> {
        if !self.secret.is_empty() {
            secrets.push(self.secret);
        }
        let failed = lazy_js::field(out, "error").as_string().is_some();
        let key = lazy_js::field(out, "site_key")
            .as_string()
            .unwrap_or_default();
        let new = key != self.site_key;
        let body = lazy_js::field(out, "body");
        if body.is_object() {
            let _ = Reflect::set(
                body.unchecked_ref::<Object>(),
                &"site_key_stored".into(),
                &new.into(),
            );
        }
        // Writes the module's log records too, before the site key's own failure can hide them.
        let reply = lazy_js::answer(ctx, p, out, 200, &secrets).await?;
        if !failed && !key_shaped(&key) {
            return Err(Error::new(
                ErrorCode::Internal,
                "turnstile: the module answered no usable site key",
            ));
        }
        if new {
            // `key_shaped`: nothing to escape.
            let value = format!("\"{key}\"");
            ctx.store
                .put_setting(TURNSTILE_SITE_KEY, &value, ctx.now)
                .await?;
            super::changed(ctx, p, "setting.put", TURNSTILE_SITE_KEY).await;
        }
        Ok(reply)
    }
}

/// A site key as Cloudflare makes them (`0x4AAA...`): it goes into every page with a form.
fn key_shaped(key: &str) -> bool {
    (1..=100).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::key_shaped;

    #[test]
    fn only_a_plain_key_reaches_a_page() {
        assert!(key_shaped("0x4AAAAAAA_b-1"));
        for bad in ["", "a b", "a\"b", "<x>", "k\u{e9}y", &"a".repeat(101)] {
            assert!(!key_shaped(bad), "{bad:?}");
        }
    }
}
