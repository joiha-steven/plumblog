mod admin;
mod api;
mod cf_token;
mod comments;
#[cfg(feature = "contract-tests")]
mod contract;
#[cfg(feature = "contract-tests")]
mod crypto_test;
pub mod d1;
mod generated_keys;
mod jobs;
mod keys;
mod lazy_js;
mod limit_key;
mod limits;
mod mail;
mod mark;
mod media;
mod package_updates;
mod pages;
mod plugin_events;
mod plugin_package;
mod reader_locales;
mod stats;
mod subrequests;
mod test_hooks;
mod theme_log;
mod theme_package;
mod theme_runtime;
mod webcrypto;
pub mod webhooks;
#[cfg(test)]
mod writes;

use worker::{Context, Env, Request, Response, Result, ScheduleContext, ScheduledEvent, event};

#[event(fetch)]
async fn fetch(req: Request, env: Env, ctx: Context) -> Result<Response> {
    #[cfg(feature = "contract-tests")]
    let start = subrequests::total();
    let res = handle(req, env, &ctx).await;
    // Log rows queued while answering finish after the answer, whoever's request ends first.
    for write in theme_log::take() {
        ctx.wait_until(write);
    }
    // Plugin events a write caused (`plugin_events::after`): after the answer, never before it.
    let sends = plugin_events::take();
    // Test builds: the request's calls in all, its events included, against the plan's limit.
    #[cfg(feature = "contract-tests")]
    if !sends.is_empty() {
        ctx.wait_until(async move {
            for send in sends {
                send.await;
            }
            let n = subrequests::total().wrapping_sub(start);
            worker::console_log!("request.subrequests counted={n}");
        });
        return res;
    }
    for send in sends {
        ctx.wait_until(send);
    }
    res
}

async fn handle(mut req: Request, env: Env, ctx: &Context) -> Result<Response> {
    // Test builds only: /__contract empties the database, so it never exists in a release build.
    #[cfg(feature = "contract-tests")]
    if let Some(res) = contract::instance(&req, &env) {
        return res;
    }
    #[cfg(feature = "contract-tests")]
    if let Some(res) = contract::handle(&req, &env).await? {
        return Ok(res);
    }
    #[cfg(feature = "contract-tests")]
    if let Some(res) = webhooks::test_routes::handle(&req, &env, ctx).await? {
        return Ok(res);
    }
    #[cfg(feature = "contract-tests")]
    if let Some(res) = crypto_test::handle(&mut req, &env).await? {
        return Ok(res);
    }
    if req.path().starts_with(api::PREFIX) || req.path() == api::MCP_PATH {
        return api::handle(req, &env).await;
    }
    let path = req.path();
    // A reply subscription mail's two links (comments::links): GET shows a button, POST acts.
    if let Some(kind) = comments::subscription_kind(&path)
        && matches!(req.method().as_ref(), "GET" | "HEAD" | "POST")
    {
        return comments::subscription_link(&req, &env, kind).await;
    }
    if let ("POST", Some((lang, slug))) =
        (req.method().as_ref(), pages::routes::comment_form(&path))
    {
        return comments::handle(&mut req, &env, lang.as_deref(), &slug).await;
    }
    // The comments script's two routes: this browser's own comments, and a Markdown preview.
    if let Some(sub) = path
        .strip_suffix("/mine")
        .map(|p| (p, true))
        .or_else(|| path.strip_suffix("/preview").map(|p| (p, false)))
        && let Some((lang, slug)) = pages::routes::comment_form(sub.0)
    {
        match (req.method().as_ref(), sub.1) {
            ("GET", true) => return comments::mine(&req, &env, lang.as_deref(), &slug).await,
            ("POST", false) => {
                return comments::preview(&mut req, &env, lang.as_deref(), &slug).await;
            }
            _ => {}
        }
    }
    // A new non-GET route here (or a GET that writes) goes in writes::OTHER (docs table).
    match (req.method().as_ref(), path.as_str()) {
        ("GET", "/healthz") => healthz(&env),
        ("GET" | "HEAD", p) if p == admin::PREFIX || p.starts_with("/admin/") => {
            admin::serve(&req, &env).await
        }
        ("GET" | "HEAD", p) if p.starts_with(media::PREFIX) => media::serve(&req, &env).await,
        ("GET" | "HEAD", _) => {
            if let Some(resp) = pages::respelled(&req)? {
                return Ok(resp);
            }
            theme_runtime::prepare(&env).await;
            pages::serve(&req, &env, ctx).await
        }
        _ => Ok(Response::empty()?.with_status(405)),
    }
}

/// Version header name; `blog deploy` waits for the new version id here before it calls a
/// deploy good (crates/cli deploy smoke check).
pub(crate) const VERSION_HEADER: &str = "x-plumblog-version";

/// `ok`, plus the running version's id from the `CF_VERSION_METADATA` binding. Without the
/// binding (an older config) there is simply no header.
fn healthz(env: &Env) -> Result<Response> {
    let mut res = Response::ok("ok")?;
    if let Some(id) = version_id(env) {
        res.headers_mut().set(VERSION_HEADER, &id)?;
    }
    Ok(res)
}

/// The running version's id, or `None` without the binding or when it is not a string.
pub(crate) fn version_id(env: &Env) -> Option<String> {
    worker::js_sys::Reflect::get(env, &"CF_VERSION_METADATA".into())
        .ok()
        .filter(worker::wasm_bindgen::JsValue::is_object)
        .and_then(|m| worker::js_sys::Reflect::get(&m, &"id".into()).ok())
        .and_then(|v| v.as_string())
}

/// The one cron trigger, every 10 minutes; `jobs::run` picks the jobs by scheduled time.
#[event(scheduled)]
async fn scheduled(event: ScheduledEvent, env: Env, ctx: ScheduleContext) {
    jobs::run(&env, event.schedule()).await;
    for write in theme_log::take() {
        ctx.wait_until(write);
    }
}
