//! The calls to the plugin Worker bound as `JOBS` (RPC): `info()`, `dispatch(event, api)` and
//! `uninstall(event, api)`. `api` is an object with one method, `call(request)`, bound to the
//! event's plugin: the plugin Worker cannot name another plugin's handle. Every call waits at
//! most `EVENT_TIMEOUT_MS`; a missing binding, a throw or no answer is an [`Unavailable`].

use std::rc::Rc;

use plumblog_model::plugin_server::{DispatchReport, EVENT_TIMEOUT_MS, Event, RuntimeInfo};
use plumblog_syslog::Scope;

use worker::js_sys::{self, Array, Function, JSON, Promise, Reflect};
use worker::wasm_bindgen::closure::Closure;
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::wasm_bindgen_futures::{JsFuture, future_to_promise};
use worker::{Env, console_error};

use super::api::{Grant, Used, answer};
use super::log::Unavailable;
use crate::d1::D1Store;
use crate::pages::PostUrls;

const BINDING: &str = "JOBS";
/// What the timer resolves to, told apart from any answer the plugin Worker gives.
const TIMED_OUT: &str = "plumblog.timeout";

/// The `JOBS` binding, or `None` on a blog not yet upgraded to two Workers.
#[must_use]
pub fn binding(env: &Env) -> Option<JsValue> {
    let b = Reflect::get(env.as_ref(), &JsValue::from_str(BINDING)).ok()?;
    (!b.is_undefined() && !b.is_null()).then_some(b)
}

/// A JSON text as a JS value (`null` if it does not parse, which our own JSON always does).
fn to_js(json: serde_json::Result<String>) -> JsValue {
    json.ok()
        .and_then(|s| JSON::parse(&s).ok())
        .unwrap_or(JsValue::NULL)
}

/// A JS value as JSON (`null` for anything JSON cannot hold).
fn from_js(v: &JsValue) -> serde_json::Value {
    JSON::stringify(v)
        .ok()
        .and_then(|s| s.as_string())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// A promise that resolves to [`TIMED_OUT`] after `ms`.
fn timer(ms: u32) -> Promise {
    Promise::new(&mut |resolve, _| {
        let set = Reflect::get(&js_sys::global(), &"setTimeout".into())
            .ok()
            .and_then(|f| f.dyn_into::<Function>().ok());
        let done = Closure::once_into_js(move || {
            let _ = resolve.call1(&JsValue::NULL, &JsValue::from_str(TIMED_OUT));
        });
        if let Some(set) = set {
            let _ = set.call2(&JsValue::NULL, &done, &JsValue::from(ms));
        }
    })
}

/// Calls `jobs.<method>(args...)` and waits for its answer, at most `EVENT_TIMEOUT_MS`.
async fn call(jobs: &JsValue, method: &str, args: &Array) -> Result<JsValue, Unavailable> {
    // A service binding call is a subrequest like a fetch.
    crate::subrequests::count();
    let f = Reflect::get(jobs, &method.into())
        .ok()
        .and_then(|f| f.dyn_into::<Function>().ok())
        .ok_or(Unavailable::Down)?;
    // Not `f.apply(jobs, args)`: `f` is an RPC stub, so reading `apply` on it names a remote
    // method, and every call failed on Cloudflare.
    let p = Reflect::apply(&f, jobs, args).map_err(|e| {
        console_error!("plugin.rpc {method} threw: {e:?}");
        Unavailable::Down
    })?;
    let race = Promise::race(&Array::of2(&Promise::resolve(&p), &timer(EVENT_TIMEOUT_MS)));
    match JsFuture::from(race).await {
        Ok(v) if v.as_string().as_deref() == Some(TIMED_OUT) => Err(Unavailable::Timeout),
        Ok(v) => Ok(v),
        Err(e) => {
            console_error!("plugin.rpc {method} failed: {e:?}");
            Err(Unavailable::Down)
        }
    }
}

/// What the deployed plugin Worker carries and has installed.
pub async fn info(jobs: &JsValue) -> Result<RuntimeInfo, Unavailable> {
    let v = call(jobs, "info", &Array::new()).await?;
    serde_json::from_value::<RuntimeInfo>(from_js(&v)).map_err(|e| {
        console_error!("plugin.rpc info: answer is not RuntimeInfo: {e}");
        Unavailable::Down
    })
}

/// What the handle's `call` needs, kept alive while the event runs.
struct Handle {
    env: Env,
    scope: Scope,
    urls: PostUrls,
    grant: Grant,
    used: Used,
}

/// Sends `event` through `method` (`dispatch` or `uninstall`) with a handle for `grant`.
pub async fn send(
    env: &Env,
    jobs: &JsValue,
    method: &str,
    event: &Event,
    grant: Grant,
    scope: &Scope,
    urls: PostUrls,
) -> Result<DispatchReport, Unavailable> {
    let h = Rc::new(Handle {
        env: env.clone(),
        scope: scope.clone(),
        urls,
        grant,
        used: Used::default(),
    });
    let for_call = Rc::clone(&h);
    let closure = Closure::<dyn FnMut(JsValue) -> Promise>::new(move |req: JsValue| {
        let h = Rc::clone(&for_call);
        let raw = from_js(&req);
        future_to_promise(async move {
            let resp = match h.env.d1("DB") {
                Ok(db) => {
                    let store = D1Store::new(db);
                    let now = worker::Date::now().as_millis();
                    let now = i64::try_from(now).unwrap_or(i64::MAX);
                    answer(&store, &h.scope, &h.urls, &h.grant, &h.used, raw, now).await
                }
                Err(e) => {
                    console_error!("plugin.api: no D1 binding DB: {e}");
                    plumblog_model::plugin_server::ApiResponse::Error(
                        plumblog_model::plugin_server::ApiError {
                            code: plumblog_model::plugin_server::ApiErrorCode::Unavailable,
                            detail: None,
                        },
                    )
                }
            };
            Ok(to_js(serde_json::to_string(&resp)))
        })
    });
    let api = js_sys::Object::new();
    let _ = Reflect::set(&api, &"call".into(), closure.as_ref());
    let out = call(
        jobs,
        method,
        &Array::of2(&to_js(serde_json::to_string(event)), &api),
    )
    .await;
    // The handle lives until the answer: a call after it is refused by the dropped closure.
    drop(closure);
    let v = out?;
    serde_json::from_value::<DispatchReport>(from_js(&v)).map_err(|e| {
        console_error!("plugin.rpc {method}: answer is not a DispatchReport: {e}");
        Unavailable::Down
    })
}
