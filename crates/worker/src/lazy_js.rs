//! Lazy JS modules (docs/ARCHITECTURE.md, Lazy JS modules): work the wasm routes and
//! authorizes, then hands to a JS module that entry.mjs `import()`s only then, so its code costs
//! neither wasm size nor a cold start elsewhere. [`MODULES`] is the allow-list: a module name
//! and the only bindings it gets. Names are constants in Rust code, never taken from a request.
//! The module receives a plain object its caller built (never the request's headers, so never
//! the session cookie or an `Authorization` header), those bindings, and optionally the
//! request body stream, untouched. It answers a plain object, which [`answer`] turns into the
//! API's reply: `{ body }` (JSON), or `{ error, detail }` (an `ErrorCode` string; `detail` is
//! only logged), each with optional `logs` written to the system log in its one format.

use plumblog_model::{Error, ErrorCode, Result};
use plumblog_syslog::EventKind;
use worker::js_sys::{self, Array, Function, JSON, Object, Promise, Reflect};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::wasm_bindgen_futures::JsFuture;
use worker::web_sys::ReadableStream;

use crate::api::{Ctx, Principal, Reply};

/// The function entry.mjs puts on `globalThis`: `(name, input, bindings, body)` imports the
/// module listed under `name` there and returns its `handle(input, bindings, body)`.
const HOOK: &str = "__plumblogLazy";

/// Each module and the bindings it may have. entry.mjs's `LAZY` lists the same names (a test
/// pins the two).
pub const MODULES: &[(&str, &[&str])] = &[
    // The admin updater (update-api.mjs): its state and migrations, the remembered token, and
    // this Worker's account and script.
    (
        "update",
        &[
            "MEDIA",
            "DB",
            "UPDATE_TOKEN",
            "CF_ACCOUNT_ID",
            "CF_SCRIPT_NAME",
        ],
    ),
];

/// The listed bindings of `module` that this Worker has, in a new object.
fn bindings(env: &JsValue, module: &str) -> std::result::Result<Object, String> {
    let (_, names) = MODULES
        .iter()
        .find(|(m, _)| *m == module)
        .ok_or_else(|| format!("lazy module {module} is not listed"))?;
    let out = Object::new();
    for name in *names {
        let key = JsValue::from_str(name);
        if let Ok(v) = Reflect::get(env, &key)
            && !v.is_undefined()
        {
            let _ = Reflect::set(&out, &key, &v);
        }
    }
    Ok(out)
}

fn js_text(e: &JsValue) -> String {
    Reflect::get(e, &"message".into())
        .ok()
        .and_then(|m| m.as_string())
        .or_else(|| e.as_string())
        .unwrap_or_else(|| "unknown error".to_owned())
}

/// Runs `module` (listed in [`MODULES`]) on `input` (a plain object) with its bindings from
/// `env` and, for a route that streams, the request `body`; the module's answer object.
///
/// # Errors
/// Technical text (for the log): module not listed, entry.mjs's hook missing, the import or
/// the handler failing.
pub async fn call(
    env: &JsValue,
    module: &str,
    input: &JsValue,
    body: Option<ReadableStream>,
) -> std::result::Result<JsValue, String> {
    let bindings = bindings(env, module)?;
    let hook = Reflect::get(&js_sys::global(), &HOOK.into())
        .ok()
        .and_then(|h| h.dyn_into::<Function>().ok())
        .ok_or("no lazy module hook (entry.mjs did not load)")?;
    let args = Array::of4(
        &module.into(),
        input,
        &bindings,
        &body.map_or(JsValue::UNDEFINED, JsValue::from),
    );
    let p = hook.apply(&JsValue::NULL, &args).map_err(|e| js_text(&e))?;
    JsFuture::from(Promise::resolve(&p))
        .await
        .map_err(|e| js_text(&e))
}

/// A field of the module's answer (`undefined` when absent).
#[must_use]
pub fn field(out: &JsValue, name: &str) -> JsValue {
    Reflect::get(out, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

/// The module's answer as the API's reply (status `ok`), after writing its `logs`. A record
/// holding any of `secrets` is dropped (the module never puts one there; this is the second
/// lock).
///
/// # Errors
/// The module's `error`, as an [`ErrorCode`] (`internal` when unknown) with its `detail`.
pub async fn answer(
    ctx: &Ctx,
    p: &Principal,
    out: &JsValue,
    ok: u16,
    secrets: &[String],
) -> Result<Reply> {
    write_logs(ctx, p, &field(out, "logs"), secrets).await;
    if let Some(code) = field(out, "error").as_string() {
        let detail = field(out, "detail").as_string().unwrap_or_default();
        return Err(Error::new(
            ErrorCode::parse(&code).unwrap_or(ErrorCode::Internal),
            format!("{code}: {detail}"),
        ));
    }
    let text = JSON::stringify(&field(out, "body"))
        .ok()
        .and_then(|s| s.as_string())
        .ok_or_else(|| Error::new(ErrorCode::Internal, "lazy module: no JSON body"))?;
    Ok(Reply::json(ok, text))
}

/// The module's records (`{kind, subject?, fields: [[key, value]...]}`) as system log events
/// by this principal; one naming an unknown kind or holding a secret is dropped and logged.
async fn write_logs(ctx: &Ctx, p: &Principal, logs: &JsValue, secrets: &[String]) {
    if !Array::is_array(logs) {
        return;
    }
    let rid = ctx.request_id.as_str();
    for rec in Array::from(logs).iter() {
        let s = |k: &str| field(&rec, k).as_string();
        let raw = field(&rec, "fields");
        let pairs = if Array::is_array(&raw) {
            Array::from(&raw)
        } else {
            Array::new()
        };
        let fields: Vec<(String, String)> = pairs
            .iter()
            .map(|f| {
                let t = |i| Reflect::get_u32(&f, i).ok().and_then(|v| v.as_string());
                (t(0).unwrap_or_default(), t(1).unwrap_or_default())
            })
            .collect();
        let subject = s("subject").unwrap_or_default();
        let leaks = fields
            .iter()
            .flat_map(|(k, v)| [k, v])
            .chain([&subject])
            .any(|t| secrets.iter().any(|x| t.contains(x.as_str())));
        let Some(kind) = s("kind")
            .and_then(|k| EventKind::parse(&k))
            .filter(|_| !leaks)
        else {
            worker::console_error!(
                "[{rid}] lazy module: log record dropped (unknown kind or a secret)"
            );
            continue;
        };
        let mut e = p.event(ctx, kind);
        if !subject.is_empty() {
            e = e.subject(&subject);
        }
        for (k, v) in &fields {
            e = e.field(k, v);
        }
        ctx.syslog(e).await;
    }
}

#[cfg(test)]
mod tests {
    use super::MODULES;

    /// entry.mjs imports exactly the listed modules, each from `<name>-api.mjs`.
    #[test]
    fn entry_lists_the_same_modules() {
        let entry = include_str!("../js/entry.mjs");
        let line = entry
            .lines()
            .find(|l| l.starts_with("const LAZY = {"))
            .expect("entry.mjs has a `const LAZY = {` line");
        assert_eq!(line.matches("import(").count(), MODULES.len(), "{line}");
        for (m, _) in MODULES {
            assert!(
                line.contains(&format!("{m}: () => import(\"./{m}-api.mjs\")")),
                "{line}"
            );
        }
    }
}
