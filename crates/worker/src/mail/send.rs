//! The one place that calls the mail service. A real site sends through the `EMAIL` binding
//! (`send_email`, Cloudflare Email Service): `env.EMAIL.send({ from, to, subject, text, headers })`,
//! `headers` an object of extra header fields (only when there are some).
//! Test builds with `PLUMBLOG_TEST_MAIL_URL` post the same fields as JSON to that local URL
//! instead, so the job runs end to end with no Cloudflare account; the real binding call itself
//! is only exercised on a real site (docs/architecture/mail.md).

use worker::wasm_bindgen::{JsCast, JsValue};
use worker::wasm_bindgen_futures::JsFuture;
use worker::{Env, console_error, js_sys};

const BINDING: &str = "EMAIL";

/// Stable codes the state keeps (`mail_state.last_error`) and the admin words.
pub const NO_BINDING: &str = "mail.no_binding";
pub const SEND_FAILED: &str = "mail.send_failed";

fn binding(env: &Env) -> Option<JsValue> {
    let b = js_sys::Reflect::get(env.as_ref(), &JsValue::from_str(BINDING)).ok()?;
    (!b.is_undefined() && !b.is_null()).then_some(b)
}

pub fn has_binding(env: &Env) -> bool {
    binding(env).is_some() || test_url(env).is_some()
}

#[cfg(feature = "contract-tests")]
fn test_url(env: &Env) -> Option<String> {
    env.var("PLUMBLOG_TEST_MAIL_URL")
        .ok()
        .map(|v| v.to_string())
}

#[cfg(not(feature = "contract-tests"))]
fn test_url(_: &Env) -> Option<String> {
    None
}

/// Sends one plain-text message with `headers` added (e.g. `List-Unsubscribe`). Errors are a
/// stable code; the service's own message (which may quote an address) goes to the Worker log only.
pub async fn send(
    env: &Env,
    from: &str,
    to: &str,
    subject: &str,
    text: &str,
    headers: &[(&str, &str)],
) -> Result<(), &'static str> {
    if let Some(url) = test_url(env) {
        return send_test(&url, from, to, subject, text, headers).await;
    }
    let b = binding(env).ok_or(NO_BINDING)?;
    let msg = js_sys::Object::new();
    for (k, v) in [
        ("from", from),
        ("to", to),
        ("subject", subject),
        ("text", text),
    ] {
        js_sys::Reflect::set(&msg, &JsValue::from_str(k), &JsValue::from_str(v))
            .map_err(|_| SEND_FAILED)?;
    }
    if !headers.is_empty() {
        let h = js_sys::Object::new();
        for (k, v) in headers {
            js_sys::Reflect::set(&h, &JsValue::from_str(k), &JsValue::from_str(v))
                .map_err(|_| SEND_FAILED)?;
        }
        js_sys::Reflect::set(&msg, &JsValue::from_str("headers"), &h).map_err(|_| SEND_FAILED)?;
    }
    let f = js_sys::Reflect::get(&b, &JsValue::from_str("send"))
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .ok_or(SEND_FAILED)?;
    crate::subrequests::count();
    let p = f.call1(&b, &msg).map_err(|e| failed(&e))?;
    JsFuture::from(js_sys::Promise::resolve(&p))
        .await
        .map(|_| ())
        .map_err(|e| failed(&e))
}

fn failed(e: &JsValue) -> &'static str {
    let why = js_sys::Reflect::get(e, &JsValue::from_str("message"))
        .ok()
        .and_then(|m| m.as_string())
        .unwrap_or_default();
    console_error!("mail: the Email binding refused the message: {why}");
    SEND_FAILED
}

#[cfg(feature = "contract-tests")]
async fn send_test(
    url: &str,
    from: &str,
    to: &str,
    subject: &str,
    text: &str,
    headers: &[(&str, &str)],
) -> Result<(), &'static str> {
    use plumblog_webhook::WebhookHttp;
    let headers: serde_json::Map<String, serde_json::Value> = headers
        .iter()
        .map(|(k, v)| ((*k).to_owned(), serde_json::Value::from(*v)))
        .collect();
    let body = serde_json::json!({ "from": from, "to": to, "subject": subject, "text": text, "headers": headers })
        .to_string();
    match crate::webhooks::Fetch
        .post(
            url,
            &[("content-type", "application/json".to_owned())],
            &body,
        )
        .await
    {
        Ok(s) if (200..300).contains(&s) => Ok(()),
        _ => Err(SEND_FAILED),
    }
}

#[cfg(not(feature = "contract-tests"))]
// Async only to match the test build's signature.
#[allow(clippy::unused_async)]
async fn send_test(
    _: &str,
    _: &str,
    _: &str,
    _: &str,
    _: &str,
    _: &[(&str, &str)],
) -> Result<(), &'static str> {
    Err(SEND_FAILED)
}
