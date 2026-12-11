//! Redirect answers, conditional responses and the reader entry point.

use super::cache::redirect_cache_control;
use super::db::{Db, ExtSource};
use super::search::SearchSource;
use super::source::ReaderSource;
use super::stored::stored_copy;
use super::{Outcome, failure, icon_answer, live, live_search_query, render_or_default};
use super::{cache, docs, due, routes, script_policy, search_limit};
use crate::d1::D1Store;
use plumblog_model::VERSION;
use worker::{Context, Env, Headers, Request, Response, Result};

/// `to` with the request's query string appended, so a utm tag survives a rename; `None` for
/// the favicon, whose target is the icon file.
pub(super) fn redirect_target(to: &str, query: Option<&str>) -> String {
    match query {
        Some(q) if to.contains('?') => format!("{to}&{q}"),
        Some(q) => format!("{to}?{q}"),
        None => to.to_owned(),
    }
}

/// Whether a redirect outcome may name its target. All stay on this site (a `/`-rooted path
/// without `//`), except [`Outcome::ExternalRedirect`], which must be https.
pub(super) fn redirect_allowed(outcome: &Outcome) -> bool {
    match outcome {
        Outcome::Redirect(to) | Outcome::Stored(to) | Outcome::TempRedirect(to) => {
            to.starts_with('/') && !to.starts_with("//")
        }
        Outcome::ExternalRedirect(to) => to.starts_with("https://"),
        Outcome::Page { .. } => false,
    }
}

/// The answer to a redirect outcome and whether the edge may keep it. A same-site target (from
/// `routes::` builders, a stored row or a validated `site_icon`) is appended to our own origin,
/// never resolved against the request; the one off-site target is the favicon's
/// ([`redirect_allowed`]). The request's query string goes along (a utm tag must survive a
/// rename), except on the favicon, whose target is the icon file. A stored row is never kept,
/// and a request with a query string neither reads nor fills the cache (the key has no
/// query, and the Location carries it).
pub(super) fn redirect_answer(
    url: &worker::Url,
    origin: &str,
    outcome: &Outcome,
    lookup: &cache::Lookup,
) -> Result<(Response, bool)> {
    let (Outcome::Redirect(to)
    | Outcome::Stored(to)
    | Outcome::TempRedirect(to)
    | Outcome::ExternalRedirect(to)) = outcome
    else {
        return Err("not a redirect".into());
    };
    if !redirect_allowed(outcome) {
        return Err(format!("refused redirect target {to:?}").into());
    }
    let external = matches!(outcome, Outcome::ExternalRedirect(_));
    let temporary = external || matches!(outcome, Outcome::TempRedirect(_));
    let stored = matches!(outcome, Outcome::Stored(_));
    let target = redirect_target(to, url.query().filter(|_| !temporary));
    let mut resp = moved(
        if external { "" } else { origin },
        &target,
        if temporary { 302 } else { 301 },
        stored || temporary,
    )?;
    resp.headers_mut().set("x-plumblog-cache", lookup.label())?;
    // Whether to keep it also needs the target to exist: see `serve`, which checks that.
    let keep = !stored && url.query().is_none() && matches!(lookup, cache::Lookup::Miss);
    Ok((resp, keep))
}

/// Whether the edge may keep this redirect. One decided from the URL's shape (`/post/`,
/// `/tag/<any>/page/1`) is kept only when its target renders a page, once per real URL: a random
/// URL's target is a 404, so it never adds an entry. The check is a render, paid on the miss
/// only (a hit costs none).
pub(super) async fn target_kept<S: ExtSource + SearchSource>(
    src: &impl ReaderSource,
    db: &S,
    choice: &crate::theme_runtime::Choice,
    outcome: &Outcome,
) -> bool {
    match outcome {
        Outcome::Redirect(to) => target_renders(src, db, choice, to).await,
        _ => true,
    }
}

/// Whether `to`, a redirect target, answers a 200 page (a post, a tag that exists, a real page
/// number). Any failure counts as no: the redirect is then answered but not kept.
pub(super) async fn target_renders<S: ExtSource + SearchSource>(
    src: &impl ReaderSource,
    db: &S,
    choice: &crate::theme_runtime::Choice,
    to: &str,
) -> bool {
    matches!(
        render_or_default(choice, src, db, to, "").await,
        Ok((Outcome::Page { status: 200, .. }, _))
    )
}

/// A redirect to `to` on this site (`Response::redirect` has immutable headers, so build it).
pub(super) fn moved(origin: &str, to: &str, status: u16, short: bool) -> Result<Response> {
    let h = Headers::new();
    h.set(
        "location",
        worker::Url::parse(&format!("{origin}{to}"))?.as_str(),
    )?;
    h.set("cache-control", redirect_cache_control(short))?;
    Ok(Response::empty()?.with_status(status).with_headers(h))
}

/// [`cache_policy`], with the longer browser freshness of the icon and the manifest.
pub(super) fn policy_for(content_type: &str, status: u16, cacheable: bool) -> (bool, &'static str) {
    let file =
        content_type == docs::SVG || content_type == docs::MANIFEST || content_type == docs::PNG;
    plumblog_cache::policy_for(file, status, cacheable)
}

/// The `ETag` of this engine build's pages of one content version and theme.
pub(super) fn etag(version: u64, tag: &str, deploy_id: Option<&str>) -> String {
    plumblog_cache::etag(version, tag, VERSION, deploy_id)
}

/// `resp`, or the 304 for it when the request named the current `ETag` and `resp` is a 200.
pub(super) fn answer_conditional(
    resp: Response,
    conditional: bool,
    etag: &str,
) -> Result<Response> {
    if !conditional || resp.status_code() != 200 {
        return Ok(resp);
    }
    let h = Headers::new();
    h.set("etag", etag)?;
    Ok(Response::empty()?.with_status(304).with_headers(h))
}

/// The request's theme snapshot and the `ETag` of its pages.
pub(super) fn choose_with_etag(
    env: &Env,
    version: u64,
    year: &'static str,
) -> (crate::theme_runtime::Choice, String) {
    let choice = crate::theme_runtime::choose(year);
    let etag = etag(
        version,
        &choice.key_tag(),
        crate::version_id(env).as_deref(),
    );
    (choice, etag)
}

/// The 301 for a reader path spelled other than our links spell it ([`routes::canonical`]),
/// query kept; lib.rs asks before [`serve`] and the theme fetch. Answered before any read or
/// render and never kept (not in the Cache API, not in R2): a key per spelling would let
/// random hex cases fill both (see [`cache_policy`]).
pub fn respelled(req: &Request) -> Result<Option<Response>> {
    let url = req.url()?;
    let Some(to) = routes::canonical(url.path()) else {
        return Ok(None);
    };
    let origin = url.origin().ascii_serialization();
    let mut resp = moved(&origin, &redirect_target(&to, url.query()), 301, true)?;
    resp.headers_mut()
        .set("x-plumblog-cache", cache::Lookup::Bypass.label())?;
    Ok(Some(resp))
}

/// Serves a reader page, from cache when possible.
pub async fn serve(req: &Request, env: &Env, ctx: &Context) -> Result<Response> {
    let url = req.url()?;
    let path = url.path().to_owned();
    let origin = url.origin().ascii_serialization();
    let d1 = match env.d1("DB") {
        Ok(d) => D1Store::new(d),
        Err(e) => return Ok(failure(&format!("D1 binding DB: {e}"))),
    };
    let db = Db(&d1);
    let src = &db;
    // Search results depend on the query string, which is in no page key or ETag: wasm never
    // caches them, entry.mjs keys them by the query (see `live`). `/<lang>/search` without `q`
    // is not a search yet: a post stored with the slug `search` is served there (cached like
    // any post); when there is none, `route` answers the form and marks it uncached.
    if let Some(query) = live_search_query(&url, &path) {
        if let Some(refusal) = search_limit::refused(req, env, &path).await? {
            return Ok(refusal);
        }
        let year = crate::theme_package::prepare(env, &d1).await;
        return live(src, &db, (&origin, &path, &query), year).await;
    }
    // From the store (every write readers can see bumps it), after any due scheduled post.
    let (version, year) = match due::version(&d1, req, env).await {
        Ok(v) => v,
        Err(e) => return Ok(failure(&format!("content version: {e}"))),
    };
    // One snapshot for the key, the ETag, the render and the stored copy (no await since).
    let (choice, etag) = choose_with_etag(env, version, year);
    // The ETag names the site's state, not a path: a 304 is only right for a page that exists,
    // so it is decided after the lookup or render (a missing path must stay a 404).
    let conditional = cache::etag_matches(req.headers().get("if-none-match")?.as_deref(), &etag);

    // No tag for installed plugins: the activation that changes them bumps `version`.
    let key = cache::key_for(env, &origin, version, &choice.key_tag(), &path);
    // A cached redirect has no query in its Location: a request that carries one is answered
    // afresh, and fills nothing.
    let lookup = match cache::get(&key).await {
        cache::Lookup::Hit(resp)
            if !(url.query().is_some() && (300..400).contains(&resp.status_code())) =>
        {
            return answer_conditional(resp, conditional, &etag);
        }
        cache::Lookup::Hit(_) => cache::Lookup::Bypass,
        other => other,
    };

    let started = worker::Date::now().as_millis();
    let (outcome, tag) = match render_or_default(&choice, src, &db, &path, "").await {
        Ok(o) => o,
        Err(e) => return Ok(failure(e.detail())),
    };
    let render_ms = worker::Date::now().as_millis().saturating_sub(started);

    match outcome {
        Outcome::Page {
            status,
            content_type,
            body,
            cacheable,
        } => {
            let h = Headers::new();
            let (body, script_src) = script_policy::prepare(&path, content_type, body, &h)?;
            // Server-Timing lets local runs and DevTools see render cost; on Cloudflare the
            // clock stands still while code runs, so it reads 0 there.
            h.set("server-timing", &format!("render;dur={render_ms}"))?;
            let (store, cache_control) = policy_for(content_type, status, cacheable);
            if store {
                h.set("etag", &etag)?;
            }
            h.set("cache-control", cache_control)?;
            crate::theme_runtime::set_served(&h, tag)?;
            let stored = if store && matches!(lookup, cache::Lookup::Miss) {
                stored_copy(
                    req,
                    env,
                    version,
                    &path,
                    &body,
                    content_type,
                    &etag,
                    cache_control,
                    &choice,
                    script_src,
                )?
            } else {
                None
            };
            let (mut resp, keep) = answer(env, &path, content_type, body, status, h).await?;
            // A missing icon object (404) or one of other inputs (served briefly) is never kept.
            let keep = store && keep && matches!(lookup, cache::Lookup::Miss);
            let kept = keep && resp.status_code() == status;
            // `miss` means rendered and kept; anything not kept (404, no-store, failure) is `bypass`.
            let label = if kept {
                lookup.label()
            } else {
                cache::Lookup::Bypass.label()
            };
            resp.headers_mut().set("x-plumblog-cache", label)?;
            if kept {
                cache::put_later(ctx, env, key, resp.cloned()?, stored);
            }
            answer_conditional(resp, conditional && store, &etag)
        }
        // Every other outcome is a redirect.
        redirect => {
            let (mut resp, keep) = match redirect_answer(&url, &origin, &redirect, &lookup) {
                Ok(r) => r,
                Err(e) => return Ok(failure(&e.to_string())),
            };
            // The one edge-cache path of redirects, the favicon's too: kept under the
            // versioned page key, so entry.mjs answers repeats without wasm.
            if keep && target_kept(src, &db, &choice, &redirect).await {
                cache::put_later(ctx, env, key, resp.cloned()?, None);
            } else {
                resp.headers_mut()
                    .set("x-plumblog-cache", cache::Lookup::Bypass.label())?;
            }
            Ok(resp)
        }
    }
}

/// A rendered page's response, and whether the edge may keep it; a PNG icon's comes from the
/// static assets or R2 ([`icon_answer`]).
pub(super) async fn answer(
    env: &Env,
    path: &str,
    content_type: &str,
    body: String,
    status: u16,
    h: Headers,
) -> Result<(Response, bool)> {
    if content_type == docs::PNG {
        // An R2 failure is a logged 500 like any render failure, never kept.
        return Ok(icon_answer(env, path, &body, status, h)
            .await
            .unwrap_or_else(|e| (failure(&format!("icon {path}: {e}")), false)));
    }
    Ok((
        Response::ok(body)?.with_status(status).with_headers(h),
        true,
    ))
}
