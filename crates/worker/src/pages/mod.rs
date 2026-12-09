//! Reader pages: home (paged), post, tag, yearly archive and 404, rendered by the theme and
//! kept in the Cache API under a key that includes the site content version.

mod cache;
mod cover;
mod db;
mod docs;
mod due;
mod folders;
pub(crate) mod menu;
mod prerender;
pub(crate) mod reader_db;
mod readiness;
pub(crate) mod routes;
#[cfg(any(test, feature = "contract-tests"))]
pub mod sample;
mod search;
mod search_limit;
pub mod source;
mod stored;
mod stored_toc;

use crate::d1::D1Store;
use crate::keys;
use crate::mark;
use cache::redirect_cache_control;
use db::{Db, ExtSource};
use folders::followable;
use plumblog_i18n::{Catalog, Key};
use plumblog_model::VERSION;
use plumblog_render::{
    Alternate, Body, IndexItem, Link, NavItem, PageInfo, Post, RelatedPost, Site, SiteIndexes,
    Theme, ThemeError, YearItem,
};
use plumblog_store::{
    PostKind, PostStatus, PostStore, READER_MAX_OFFSET, ReaderStore, SettingsStore, comment,
    other_spelling, post_key,
};
use routes::Route;
use search::SearchSource;
use source::{Filter, IndexPresence, ReaderSource, Settings, StoredPost};
use std::cell::{Cell, RefCell};
use stored::{render_stored, stored_copy};
use worker::{Context, Env, Headers, Request, Response, Result, console_error};

pub(crate) use prerender::{PRERENDER_JOB, cron as store_cron};

/// Where the default theme's `assets/` folder is served (Workers static assets).
/// The stamp in the path (build.rs: a hash of the bundled assets) lets them be cached for a
/// year (`_headers`, scripts/assemble-assets): a changed file has a new path, so during a deploy
/// an old page never gets a new file nor a new page an old one.
pub const THEME_ASSETS_URL: &str = concat!("/theme/spring/", env!("PLUMBLOG_ASSET_STAMP"));

/// Where bundled plugin `name`'s `assets/` folder is served: `/plugin/<name>/<stamp>/...`.
pub fn plugin_assets_url(name: &str) -> String {
    format!("/plugin/{name}/{}", env!("PLUMBLOG_ASSET_STAMP"))
}

/// Posts suggested on the 404 page.
const NOT_FOUND_SUGGESTIONS: usize = 5;

/// What a request ends as, before it becomes a `Response`.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Page {
        status: u16,
        content_type: &'static str,
        body: String,
        /// False when part of the page fell back after a failed store read: serve it, but
        /// never let a cache keep it (see `cache_policy`).
        cacheable: bool,
    },
    /// A deterministic redirect (the default language's prefixed URL to its root, a page-1
    /// URL...): the same until the content version changes. The edge keeps it only when the
    /// target renders a page, so random URLs of these shapes cannot fill the cache.
    Redirect(String),
    /// A redirect an owner or a rename stored in `redirects`. Not kept by the edge, and the
    /// browser may keep it for an hour only: a post may later take the old address back.
    Stored(String),
    /// `/favicon.ico` only: a 302 browsers may keep for an hour, since the target follows the
    /// `site_icon` setting and a permanent redirect would pin the old icon.
    TempRedirect(String),
    /// The favicon's 302 to the owner's off-site `site_icon`, the only redirect that leaves the
    /// site. Built by [`favicon`] alone: never from anything in the request.
    ExternalRedirect(String),
}

/// `to` with the request's query string appended, so a utm tag survives a rename; `None` for
/// the favicon, whose target is the icon file.
fn redirect_target(to: &str, query: Option<&str>) -> String {
    match query {
        Some(q) if to.contains('?') => format!("{to}&{q}"),
        Some(q) => format!("{to}?{q}"),
        None => to.to_owned(),
    }
}

/// Whether a redirect outcome may name its target. All stay on this site (a `/`-rooted path
/// without `//`), except [`Outcome::ExternalRedirect`], which must be https.
fn redirect_allowed(outcome: &Outcome) -> bool {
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
fn redirect_answer(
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
async fn target_kept<S: ExtSource + SearchSource>(
    src: &impl ReaderSource,
    db: &S,
    outcome: &Outcome,
) -> bool {
    match outcome {
        Outcome::Redirect(to) => target_renders(src, db, to).await,
        _ => true,
    }
}

/// Whether `to`, a redirect target, answers a 200 page (a post, a tag that exists, a real page
/// number). Any failure counts as no: the redirect is then answered but not kept.
async fn target_renders<S: ExtSource + SearchSource>(
    src: &impl ReaderSource,
    db: &S,
    to: &str,
) -> bool {
    matches!(
        render_or_default(&crate::theme_runtime::choose(), src, db, to, "").await,
        Ok((Outcome::Page { status: 200, .. }, _))
    )
}

/// A redirect to `to` on this site (`Response::redirect` has immutable headers, so build it).
fn moved(origin: &str, to: &str, status: u16, short: bool) -> Result<Response> {
    let h = Headers::new();
    h.set(
        "location",
        worker::Url::parse(&format!("{origin}{to}"))?.as_str(),
    )?;
    h.set("cache-control", redirect_cache_control(short))?;
    Ok(Response::empty()?.with_status(status).with_headers(h))
}

/// Why a page could not be rendered: the theme's templates failed (a pushed theme may then
/// fall back to the default), or anything else (storage, the theme failing to load), which
/// takes the plain error path.
#[derive(Debug, PartialEq, Eq)]
pub enum RenderError {
    Theme(String),
    Other(String),
}

impl RenderError {
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::Theme(d) | Self::Other(d) => d,
        }
    }
}

/// The theme pages render with (pushed or embedded default; see `crate::theme_runtime`).
fn theme() -> std::result::Result<crate::theme_runtime::ActiveTheme, &'static ThemeError> {
    crate::theme_runtime::current()
}

/// The theme with this site's stored options and enabled plugins, and whether both were
/// read. Reading them may fail (D1 hiccup): the page then uses defaults rather than failing,
/// the log says why, and the caller must not let it be cached.
async fn configured(
    base: &Theme,
    ext: &impl ExtSource,
) -> std::result::Result<(Theme, bool), String> {
    // One read feeds both, so one failure drops theme and plugin options to defaults together
    // (`complete = false`, both log lines).
    let mut complete = true;
    let bundled = base.plugin_names();
    let (stored, plugins) = match ext.render_options(base.name(), &bundled).await {
        Ok(v) => v,
        Err(e) => {
            warn(&format!(
                "option.read_failed owner=theme:{} detail={e}",
                base.name()
            ));
            if !bundled.is_empty() {
                warn(&format!("plugin.read_failed detail={e}"));
            }
            complete = false;
            (Vec::new(), Vec::new())
        }
    };
    // A plugin whose Worker bindings are missing (plugin.toml `requires`) is not active, so
    // none of its partials render; the admin's plugin list says why.
    let plugins: Vec<_> = plugins
        .into_iter()
        .filter(|(id, _)| crate::theme_runtime::missing(base.plugin_requires(id)).is_empty())
        .collect();
    let (theme, problems) = base.with_options(&stored, &plugins);
    for p in problems {
        warn(&p);
    }
    Ok((theme, complete))
}

pub(crate) use plumblog_cache::{CROSSED_ICON_CACHE, SEARCH_CACHE_CONTROL};
#[cfg(test)]
use plumblog_cache::{FILE_CACHE_CONTROL, cache_policy};

/// [`cache_policy`], with the longer browser freshness of the icon and the manifest.
fn policy_for(content_type: &str, status: u16, cacheable: bool) -> (bool, &'static str) {
    let file =
        content_type == docs::SVG || content_type == docs::MANIFEST || content_type == docs::PNG;
    plumblog_cache::policy_for(file, status, cacheable)
}

/// The `ETag` of this engine build's pages of one content version and theme.
fn etag(version: u64, tag: &str, deploy_id: Option<&str>) -> String {
    plumblog_cache::etag(version, tag, VERSION, deploy_id)
}

/// `resp`, or the 304 for it when the request named the current `ETag` and `resp` is a 200.
fn answer_conditional(resp: Response, conditional: bool, etag: &str) -> Result<Response> {
    if !conditional || resp.status_code() != 200 {
        return Ok(resp);
    }
    let h = Headers::new();
    h.set("etag", etag)?;
    Ok(Response::empty()?.with_status(304).with_headers(h))
}

/// The request's theme snapshot and the `ETag` of its pages.
fn choose_with_etag(env: &Env, version: u64) -> (crate::theme_runtime::Choice, String) {
    let choice = crate::theme_runtime::choose();
    let etag = etag(version, choice.tag, crate::version_id(env).as_deref());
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
        crate::theme_package::prepare(env, &d1).await;
        return live(src, &db, &origin, &path, &query).await;
    }
    // From the store (every write readers can see bumps it), after any due scheduled post.
    let version = match due::version(&d1, req, env).await {
        Ok(v) => v,
        Err(e) => return Ok(failure(&format!("content version: {e}"))),
    };
    // One snapshot for the key, the ETag, the render and the stored copy (no await since).
    let (choice, etag) = choose_with_etag(env, version);
    // The ETag names the site's state, not a path: a 304 is only right for a page that exists,
    // so it is decided after the lookup or render (a missing path must stay a 404).
    let conditional = cache::etag_matches(req.headers().get("if-none-match")?.as_deref(), &etag);

    // No tag for installed plugins: the activation that changes them bumps `version`.
    let key = cache::key_for(env, &origin, version, choice.tag, &path);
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
            h.set("content-type", content_type)?;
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
            if keep && target_kept(src, &db, &redirect).await {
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
async fn answer(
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

/// Where the admin's PNG icon of `size` is kept (bucket `MEDIA`). One fixed key per size, so a
/// re-upload replaces it. `blog backup` copies only what the `media` table lists, so it has no
/// copy of these; `blog restore` removes the hash rows with them, and the site serves its SVG
/// owner's icon without PNGs until the owner next opens Settings, which draws them again.
#[must_use]
pub fn icon_png_key(size: u16) -> String {
    format!("site/icon-{size}.png")
}

/// The R2 object metadata naming the inputs hash a stored PNG icon was drawn from.
pub const ICON_HASH_META: &str = "hash";

thread_local! {
    /// Keys already warned about in this isolate: a crossed icon is requested on every page
    /// view until Settings redraws it, and one line per isolate says enough. Never cleared, so a
    /// long-lived isolate logs a later crossing of the same size only once too: acceptable, as
    /// the status the admin reads reports every stale size, and the set holds at most three keys.
    static CROSSED_WARNED: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::default();
}

/// The answer to a PNG icon route that `route` found current (`hash`), and whether the edge may
/// keep it. The stored object carrying that hash is the icon. One carrying another hash (two
/// tabs uploading while the inputs changed, so row and object were written in crossed order) is
/// still a picture of this site's icon: it is served with a one-minute cache, kept nowhere, and
/// warned about once, since the page links it and a 404 would show a broken icon; the status
/// reports the size stale, so the next Settings visit redraws it. Only a missing object (an
/// upload lost between its R2 put and its hash row) is a 404 that nothing keeps, and a warning.
async fn icon_answer(
    env: &Env,
    path: &str,
    hash: &str,
    status: u16,
    h: Headers,
) -> Result<(Response, bool)> {
    let size = match routes::parse(path) {
        Route::IconPng(size) if status == 200 => size,
        _ => {
            return Ok((
                failure(&format!("png outcome on {path} status={status}")),
                false,
            ));
        }
    };
    // No hash: the plumblog mark (no `site_icon`), a static asset of this deploy.
    if hash.is_empty() {
        crate::subrequests::count();
        // The host is ignored by the assets binding; only the path picks the file.
        let url = format!("https://assets.invalid/_icon/site-{size}.png");
        let mut file = env.assets("ASSETS")?.fetch(url, None).await?;
        if file.status_code() != 200 {
            let why = format!("icon {path}: asset: HTTP {}", file.status_code());
            return Ok((failure(&why), false));
        }
        let png = file.bytes().await?;
        return Ok((Response::from_bytes(png)?.with_headers(h), true));
    }
    let key = icon_png_key(size);
    let object = env.bucket("MEDIA")?.get(&key).execute().await?;
    let found = match &object {
        Some(o) => o
            .custom_metadata()
            .ok()
            .and_then(|m| m.get(ICON_HASH_META).cloned()),
        None => None,
    };
    let crossed = object.is_some() && found.as_deref() != Some(hash);
    if crossed {
        let first = CROSSED_WARNED.with(|w| w.borrow_mut().insert(key.clone()));
        if first {
            worker::console_warn!(
                "pages: icon.png_crossed path={path} key={key} want_hash={hash} object_hash={found:?}: \
                 serving it for 60 s until the admin draws it again (Settings)"
            );
        }
    }
    let bytes = if let Some(b) = object.as_ref().and_then(worker::Object::body) {
        Some(b.bytes().await?)
    } else {
        worker::console_warn!(
            "pages: icon.png_missing path={path} key={key} want_hash={hash}: \
             answering 404 until the admin uploads it again (Settings)"
        );
        None
    };
    let Some(bytes) = bytes else {
        let nf = Headers::new();
        nf.set("content-type", "text/plain; charset=utf-8")?;
        nf.set("cache-control", "no-store")?;
        let resp = Response::ok(core_text("en", keys::PAGE_NOT_FOUND))?
            .with_status(404)
            .with_headers(nf);
        return Ok((resp, false));
    };
    h.set("content-type", docs::PNG)?;
    if crossed {
        // Not the inputs the ETag names: no validator, a short life, and no edge copy.
        h.delete("etag")?;
        h.set("cache-control", CROSSED_ICON_CACHE)?;
    }
    Ok((Response::from_bytes(bytes)?.with_headers(h), !crossed))
}

/// The PNG icon inputs of this site, read as a page render reads them: what `GET
/// /api/v1/site/icons` answers.
///
/// # Errors
/// The theme, its options or the settings could not be read; a hash from defaults would name
/// other inputs than the pages use, so there is no partial answer.
pub async fn icon_status(
    store: &D1Store,
) -> std::result::Result<(docs::IconPngs, Settings), String> {
    let base = theme().map_err(|e| format!("theme: {e}"))?;
    let db = Db(store);
    let (theme, complete) = configured(&base, &db).await?;
    if !complete {
        return Err("theme options unreadable".to_owned());
    }
    let settings = db.settings().await.map_err(err)?;
    Ok((docs::icon_pngs(&theme, &settings), settings))
}

/// The `q` of a request the search page answers live (never cached by wasm; entry.mjs may keep
/// it under the query's key, see `live`), else `None`: `/search` always, `/<lang>/search` only
/// with a `q` parameter, so one without it can still serve a post stored with the slug `search`. `?q=` is a search even when empty; a blank keeps `route` from
/// reading it as "no q".
fn live_search_query(url: &worker::Url, path: &str) -> Option<String> {
    let q = url
        .query_pairs()
        .find(|(k, _)| k == "q")
        .map(|(_, v)| v.into_owned());
    match routes::parse(path) {
        Route::Search { lang: None } => {}
        Route::Search { lang: Some(_) } if q.is_some() => {}
        _ => return None,
    }
    Some(match q {
        Some(v) if !v.is_empty() => v,
        Some(_) => " ".to_owned(),
        None => String::new(),
    })
}

/// A search page: no `ETag` (it would need the query). A 200 the store fully answered says
/// `public` with [`SEARCH_CACHE_CONTROL`], which entry.mjs takes as leave to keep it under the
/// query's key; anything else is `no-store`.
async fn live<S: ExtSource + SearchSource>(
    src: &impl ReaderSource,
    db: &S,
    origin: &str,
    path: &str,
    query: &str,
) -> Result<Response> {
    let (outcome, tag) =
        match render_or_default(&crate::theme_runtime::choose(), src, db, path, query).await {
            Ok(o) => o,
            Err(e) => return Ok(failure(e.detail())),
        };
    let (status, content_type, body, cacheable) = match outcome {
        Outcome::Page {
            status,
            content_type,
            body,
            cacheable,
        } => (status, content_type, body, cacheable),
        // Built by `search_redirect` from a constant path: never leaves the site.
        Outcome::Redirect(to) | Outcome::Stored(to) if to.starts_with("/search") => {
            let url = worker::Url::parse(&format!("{origin}{to}"))?;
            return Response::redirect_with_status(url, 301);
        }
        Outcome::Redirect(to)
        | Outcome::Stored(to)
        | Outcome::TempRedirect(to)
        | Outcome::ExternalRedirect(to) => {
            return Ok(failure(&format!("live page redirected to {to:?}")));
        }
    };
    let h = Headers::new();
    h.set("content-type", content_type)?;
    let keep = status == 200 && cacheable;
    h.set(
        "cache-control",
        if keep {
            SEARCH_CACHE_CONTROL
        } else {
            "no-store"
        },
    )?;
    let label = if keep {
        cache::Lookup::Miss
    } else {
        cache::Lookup::Bypass
    };
    h.set("x-plumblog-cache", label.label())?;
    crate::theme_runtime::set_served(&h, tag)?;
    Ok(Response::ok(body)?.with_status(status).with_headers(h))
}

/// [`render`], and when a pushed theme's templates fail, [`render_with`] the embedded
/// default (`crate::theme_runtime::fallback`), never cached; any other error is returned as
/// it is. `.1` is the `x-plumblog-theme` value: the pushed theme's tag when it rendered the
/// page, else `None`.
async fn render_or_default<S: ExtSource + SearchSource>(
    choice: &crate::theme_runtime::Choice,
    src: &impl ReaderSource,
    db: &S,
    path: &str,
    query: &str,
) -> std::result::Result<(Outcome, Option<&'static str>), RenderError> {
    let detail = match render_in(choice, src, db, db, path, query).await {
        Ok(o) => return Ok((o, choice.served())),
        Err(RenderError::Theme(d)) => d,
        Err(e) => return Err(e),
    };
    let Some(base) = crate::theme_runtime::fallback(path, &detail) else {
        return Err(RenderError::Theme(detail));
    };
    let mut out = render_with_ready(base, choice.ready, src, db, db, path, query).await?;
    if let Outcome::Page { cacheable, .. } = &mut out {
        *cacheable = false;
    }
    Ok((out, None))
}

/// Plain-text 500 from the core locale, for when the theme or the data cannot produce a page.
fn failure(detail: &str) -> Response {
    console_error!("pages: render failed: {detail}");
    let text = core_text("en", keys::PAGE_FAILED);
    let mut res =
        Response::error(text, 500).unwrap_or_else(|_| Response::empty().expect("empty response"));
    // A failure is nobody's page: no cache (the edge's default for a 500 included) may keep it.
    let _ = res.headers_mut().set("cache-control", "no-store");
    res
}

pub(crate) fn core_text(lang: &str, key: Key) -> String {
    use crate::reader_locales::core_strings;
    Catalog::new(core_strings(lang), core_strings("en"))
        .with_lang(lang)
        .t(key, &[])
}

/// Routes and renders without touching the runtime, so every route is testable on the host.
///
/// # Errors
/// A storage or template failure, as a detail for the log.
/// Takes no request origin on purpose: the Host header is the client's to choose, so it must
/// never reach a public URL (canonical, feed and entry ids, sitemap).
///
/// `ext` gives the theme its stored options and post pages their comments; `query` is the
/// `q` parameter, read only by the search route, which `search` serves. The comment form's
/// `?comment=` result is shown by theme JS, so it never changes the page or its cache key.
#[cfg(test)]
pub async fn render(
    src: &impl ReaderSource,
    ext: &impl ExtSource,
    search: &impl SearchSource,
    path: &str,
    query: &str,
) -> std::result::Result<Outcome, RenderError> {
    render_in(
        &crate::theme_runtime::choose(),
        src,
        ext,
        search,
        path,
        query,
    )
    .await
}

/// [`render`] with the theme and readiness a request already chose.
///
/// # Errors
/// A storage or template failure, as a detail for the log.
pub async fn render_in(
    choice: &crate::theme_runtime::Choice,
    src: &impl ReaderSource,
    ext: &impl ExtSource,
    search: &impl SearchSource,
    path: &str,
    query: &str,
) -> std::result::Result<Outcome, RenderError> {
    let base = choice
        .theme
        .clone()
        .map_err(|e| RenderError::Other(format!("theme: {e}")))?;
    let mut out = render_with_ready(&base, choice.ready, src, ext, search, path, query).await?;
    if let Outcome::Page { cacheable, .. } = &mut out {
        // Built without an installed plugin whose read failed: never under the full set's key.
        *cacheable &= choice.complete;
    }
    Ok(out)
}

/// [`render`] with `base` instead of the active theme.
///
/// # Errors
/// A storage or template failure, as a detail for the log.
#[cfg(test)]
pub async fn render_with(
    base: &Theme,
    src: &impl ReaderSource,
    ext: &impl ExtSource,
    search: &impl SearchSource,
    path: &str,
    query: &str,
) -> std::result::Result<Outcome, RenderError> {
    let ready = crate::reader_locales::locales_ready();
    render_with_ready(base, ready, src, ext, search, path, query).await
}

/// [`render_with`] for a `base` chosen when `ready` was read (`theme_runtime::choose`): the
/// asset may have loaded since, which does not make a page built without it cacheable.
///
/// # Errors
/// A storage or template failure, as a detail for the log.
pub async fn render_with_ready(
    base: &Theme,
    ready: bool,
    src: &impl ReaderSource,
    ext: &impl ExtSource,
    search: &impl SearchSource,
    path: &str,
    query: &str,
) -> std::result::Result<Outcome, RenderError> {
    let (theme, complete) = configured(base, ext).await.map_err(RenderError::Other)?;
    let probe = readiness::Probe::default();
    let mut out = route(src, theme, ext, search, path, query, &probe)
        .await
        .map_err(|d| {
            if probe.failed.get() {
                RenderError::Theme(d)
            } else {
                RenderError::Other(d)
            }
        })?;
    if let Outcome::Page { cacheable, .. } = &mut out {
        // A page in a language whose text is in the asset may lack it until the asset loaded.
        *cacheable &= complete && readiness::cacheable_in(ready, &probe.lang.borrow());
    }
    Ok(out)
}

/// Store reads for pages, over D1, for routes outside this module (admin, `crate::contract`).
pub(crate) fn db_source(store: &D1Store) -> Db<'_, D1Store> {
    Db(store)
}

/// A draft as the editor holds it, with its settings resolved to what the post page shows.
pub struct Draft {
    pub title: String,
    pub markdown: String,
    /// Empty: the site's language.
    pub lang: String,
    /// Empty: the automatic excerpt, as on a saved post.
    pub excerpt: String,
    pub slug: String,
    pub is_page: bool,
    /// Unix seconds: the post's publish date, or now for one not yet published.
    pub published_at: i64,
    pub tags: Vec<source::Tag>,
    pub cover: Option<plumblog_store::ReaderCover>,
    pub series: Option<source::PostSeries>,
    pub author: Option<source::PostAuthor>,
}

/// Marks the preview page, so the editor tells it from any other HTML its frame may get (a
/// proxy's error page): the frame cannot read the status code.
pub const PREVIEW_MARK: &str = "<meta name=\"plumblog-preview\" content=\"1\">";

/// The page a draft would publish as, rendered with the site's theme and options: the admin
/// preview. Built through the post page's own conversion (`to_render`), so the excerpt, tags,
/// cover, series, author and date show as they will once published. Served at `/api/preview`
/// (`crate::api::preview`); test builds also serve it as `/__preview` (`crate::contract`) for
/// the admin mock, which has no session.
///
/// # Errors
/// A storage or template failure, as a detail for the log.
pub async fn preview(
    src: &impl ReaderSource,
    ext: &impl ExtSource,
    draft: Draft,
) -> std::result::Result<String, String> {
    let base = theme().map_err(|e| format!("theme: {e}"))?;
    let (theme, _) = configured(&base, ext).await?;
    // The admin frames the preview: plugin `html` options (owner code) stay out of it.
    let theme = theme.for_preview();
    let settings = src.settings().await.map_err(err)?;
    let failed = Cell::new(false);
    let origin = public_origin(&settings);
    let mut p = Pages {
        src,
        theme,
        site: site(&settings, &settings.lang),
        info: PageInfo {
            lang: settings.lang.clone(),
            canonical: format!("{origin}/"),
            origin: origin.to_owned(),
        },
        per: settings.per_page.max(1),
        settings: &settings,
        complete: Cell::new(true),
        theme_failed: &failed,
        footer: None,
        menu: RefCell::new(None),
        menu_read: Cell::new(true),
        all_presence: RefCell::new(None),
    };
    p.site.touch_icon_url = p.touch_icon_url();
    let mut body =
        plumblog_markdown::render(&draft.markdown, plumblog_markdown::Options::default());
    // As stored on save: a written excerpt replaces the automatic one, and the post page
    // shows it as written.
    let written = (!draft.excerpt.trim().is_empty()).then(|| draft.excerpt.clone());
    if let Some(e) = &written {
        body.excerpt.clone_from(e);
    }
    let stored = StoredPost {
        id: plumblog_model::PostId(0),
        lang: if draft.lang.is_empty() {
            settings.lang.clone()
        } else {
            draft.lang
        },
        slug: draft.slug,
        title: draft.title,
        published_at: draft.published_at,
        pinned: false,
        is_page: draft.is_page,
        comments_enabled: false,
        excerpt: written,
        cover: draft.cover.as_ref().map(cover::build),
        body,
        tags: draft.tags,
        translations: Vec::new(),
        series: draft.series,
        // A static page names no author, as `reader_db::from_full`.
        author: draft.author.filter(|_| !draft.is_page),
    };
    let post = to_render(&stored, &settings);
    // A draft has no comments yet; the preview shows the page as it publishes.
    p.render(&Body::Post {
        post: &post,
        prev: None,
        next: None,
        comments: None,
    })
    .map(|html| marked(&without_scripts(&html)))
}

/// The page with [`PREVIEW_MARK`] first in its `<head>`.
fn marked(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    match lower.find("<head>") {
        Some(i) => {
            let at = i + "<head>".len();
            format!("{}{PREVIEW_MARK}{}", &html[..at], &html[at..])
        }
        // A theme without a plain `<head>`: the editor then reports a failed preview, which
        // says the theme is broken rather than showing a page it cannot vouch for.
        None => html.to_owned(),
    }
}

/// The page with its `<script>` elements removed. The preview frame runs no scripts (it shares
/// the admin's origin so theme fonts load), so they would only fill the console with blocked
/// script errors; the page is complete without them.
fn without_scripts(html: &str) -> String {
    // ASCII lowercasing keeps byte offsets, so indexes found in `lower` apply to `html`.
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(i) = lower[at..].find("<script").map(|i| at + i) {
        out.push_str(&html[at..i]);
        at = lower[i..]
            .find("</script>")
            .map_or(html.len(), |j| i + j + "</script>".len());
    }
    out.push_str(&html[at..]);
    out
}

#[expect(clippy::too_many_lines, reason = "one match over every route")]
async fn route(
    src: &impl ReaderSource,
    theme: Theme,
    ext: &impl ExtSource,
    search: &impl SearchSource,
    path: &str,
    query: &str,
    probe: &readiness::Probe,
) -> std::result::Result<Outcome, String> {
    let failed = &probe.failed;
    // The settings read also answers the footer links of the page's language.
    let parsed = routes::parse(path);
    let (settings, footer) = src
        .settings_and_presence(lang_hint(&parsed))
        .await
        .map_err(err)?;
    // A site in one language has one set of index pages, the site language's: a translation
    // read at `/<lang>/<slug>` links them too (audit S1), so its presence is read again for the
    // site language. One more query, on these pages only, on a cache miss.
    let footer = if settings.one_language() && footer.lang != settings.lang {
        src.index_presence(std::slice::from_ref(&settings.lang))
            .await
            .map_err(err)?
            .pop()
            .unwrap_or(footer)
    } else {
        footer
    };
    readiness::page_lang(path, &settings).clone_into(&mut probe.lang.borrow_mut());
    let origin = public_origin(&settings);
    let mut p = Pages {
        src,
        theme,
        site: site(&settings, &settings.lang),
        info: PageInfo {
            lang: settings.lang.clone(),
            // Upper hex, as every link spells it: `%e6` and `%E6` are one page.
            canonical: format!("{origin}{}", plumblog_model::slug::encode_path(path)),
            origin: origin.to_owned(),
        },
        per: settings.per_page.max(1),
        settings: &settings,
        complete: Cell::new(true),
        theme_failed: failed,
        footer: Some(footer),
        menu: RefCell::new(None),
        menu_read: Cell::new(false),
        all_presence: RefCell::new(None),
    };
    p.site.touch_icon_url = p.touch_icon_url();
    if settings.one_language()
        && let Some(outcome) = p.unprefixed(&parsed, path, query, ext).await?
    {
        return Ok(outcome);
    }
    let mut form_only = false;
    let page = match parsed {
        Route::Redirect(to) => return Ok(Outcome::Redirect(to)),
        Route::Home { page } => p.home(&settings.lang, page).await?,
        // The default language's home is the root, one URL.
        Route::LangFirstPage { lang } if lang == settings.lang => {
            return Ok(Outcome::Redirect(routes::home_page(1)));
        }
        Route::LangFirstPage { lang } if settings.languages.contains(&lang) => {
            return Ok(Outcome::Redirect(routes::lang_home(&lang, 1)));
        }
        Route::LangHome { lang, page } if lang == settings.lang => {
            return Ok(Outcome::Redirect(routes::home_page(page)));
        }
        Route::LangHome { lang, page } if settings.languages.contains(&lang) => {
            p.home(&lang, page).await?
        }
        // Not a site language: `/abc/` may still be a default-language post with a trailing
        // slash (the redirect it always had); anything else is a 404.
        Route::LangHome { lang, page: 1 } => {
            if src.post_exists(&settings.lang, &lang).await.map_err(err)? {
                return Ok(Outcome::Redirect(routes::post(&lang)));
            }
            None
        }
        // The default language lives at the root: its `/<lang>/` form has one URL, the root.
        Route::Post {
            lang: Some(l),
            slug,
        } if l == settings.lang => return p.root_or_stored(path, routes::post(&slug)).await,
        r @ (Route::Post { .. }
        | Route::Tag { .. }
        | Route::Series { .. }
        | Route::Author { .. }
        | Route::TaxonFirstPage { .. }
        | Route::TaxonIndex { .. }) => match p.taxon_route(r, ext).await? {
            Step::Page(html) => html,
            Step::Redirect(to) => return Ok(Outcome::Redirect(to)),
            Step::Root(to) => return p.root_or_stored(path, to).await,
        },
        r @ (Route::Archive { .. }
        | Route::ArchiveFirstPage { .. }
        | Route::ArchiveIndex { .. }) => match p.archive_route(r, ext).await? {
            Step::Page(html) => html,
            Step::Redirect(to) => return Ok(Outcome::Redirect(to)),
            Step::Root(to) => return p.root_or_stored(path, to).await,
        },
        Route::Search { lang: None } => p.search(search, query, &settings.lang).await?,
        Route::Search { lang: Some(l) } if l == settings.lang => {
            return Ok(Outcome::Redirect(search_redirect(query)));
        }
        Route::Search { lang: Some(l) } if settings.languages.contains(&l) => {
            p.lang_search(search, ext, query, &l, &mut form_only)
                .await?
        }
        Route::Feed { lang, format } => return p.feed_outcome(path, lang.as_deref(), format).await,
        Route::Sitemap => return Ok(doc(docs::XML, p.sitemap(&settings).await?)),
        Route::Robots => return Ok(doc(docs::TEXT, docs::robots(origin))),
        Route::Llms => return Ok(doc(docs::TEXT, p.llms(&settings).await?)),
        Route::Icon => return Ok(doc(docs::SVG, mark::plum_icon(mark::SITE_PLATE, false))),
        Route::IconMaskable => {
            return Ok(doc(docs::SVG, mark::plum_icon(mark::SITE_PLATE, true)));
        }
        // Stale or never drawn: a 404 like any other, so nothing keeps it and the admin's next
        // upload shows at once.
        Route::IconPng(size) => {
            return Ok(match p.icon_png(size) {
                Some(hash) => doc(docs::PNG, hash),
                None => p.missing(path).await?,
            });
        }
        Route::Manifest => return Ok(doc(docs::MANIFEST, p.manifest())),
        Route::Favicon => return Ok(favicon(&settings)),
        // `/<seg>/search` where `seg` is no site language: an ordinary post path as before.
        Route::Search { lang: Some(l) } => p.post(&l, "search", ext).await?,
        // A language home past page 1 of an unlisted language, or nothing at all.
        Route::LangHome { .. } | Route::LangFirstPage { .. } | Route::NotFound => None,
    };
    let mut out = match page {
        Some(html) => doc(HTML, html),
        None => p.missing(path).await?,
    };
    if let Outcome::Page { cacheable, .. } = &mut out {
        *cacheable &= p.complete.get() && !form_only;
    }
    Ok(out)
}

/// Most rows a tag or series index lists: the most used ones, then alphabetical. A busier site
/// cuts the rarest (logged as `index.cut`): the page stays readable and the read bounded.
const INDEX_MAX: usize = 500;

/// The alphabetical key of an index entry: lowercase, with Vietnamese accents folded so
/// accented vowels sort as their base letter and d-stroke as d (a-breve beside a, etc.). Combining marks (decomposed text) are
/// dropped. A full collation is not worth a new crate; ties fall back to the plain name.
fn fold(name: &str) -> String {
    // Vietnamese vowels with marks, as escapes (source files stay ASCII).
    const VOWELS: [(char, &str); 6] = [
        (
            'a',
            "\u{E0}\u{E1}\u{1EA3}\u{E3}\u{1EA1}\u{103}\u{1EB1}\u{1EAF}\u{1EB3}\u{1EB5}\u{1EB7}\u{E2}\u{1EA7}\u{1EA5}\u{1EA9}\u{1EAB}\u{1EAD}",
        ),
        (
            'e',
            "\u{E8}\u{E9}\u{1EBB}\u{1EBD}\u{1EB9}\u{EA}\u{1EC1}\u{1EBF}\u{1EC3}\u{1EC5}\u{1EC7}",
        ),
        ('i', "\u{EC}\u{ED}\u{1EC9}\u{129}\u{1ECB}"),
        (
            'o',
            "\u{F2}\u{F3}\u{1ECF}\u{F5}\u{1ECD}\u{F4}\u{1ED3}\u{1ED1}\u{1ED5}\u{1ED7}\u{1ED9}\u{1A1}\u{1EDD}\u{1EDB}\u{1EDF}\u{1EE1}\u{1EE3}",
        ),
        (
            'u',
            "\u{F9}\u{FA}\u{1EE7}\u{169}\u{1EE5}\u{1B0}\u{1EEB}\u{1EE9}\u{1EED}\u{1EEF}\u{1EF1}",
        ),
        ('y', "\u{1EF3}\u{FD}\u{1EF7}\u{1EF9}\u{1EF5}"),
    ];
    name.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| {
            if c == '\u{111}' {
                return 'd';
            }
            VOWELS
                .iter()
                .find(|(_, set)| set.contains(c))
                .map_or(c, |(base, _)| *base)
        })
        .collect()
}

/// The language a route names in its path, whose footer flags the settings read also returns
/// (`None`: the default language).
fn lang_hint(r: &Route) -> Option<&str> {
    match r {
        Route::Post { lang, .. }
        | Route::Tag { lang, .. }
        | Route::Series { lang, .. }
        | Route::Feed { lang, .. }
        | Route::Search { lang }
        | Route::TaxonIndex { lang, .. } => lang.as_deref(),
        Route::LangHome { lang, .. }
        | Route::LangFirstPage { lang }
        | Route::TaxonFirstPage { lang, .. } => Some(lang),
        _ => None,
    }
}

/// What a tag, series or not-translated post route comes to.
enum Step {
    Page(Option<String>),
    Redirect(String),
    /// The default language's prefixed URL, whose one URL is the root.
    Root(String),
}

/// How a tag or series route's language prefix resolves.
enum Choice {
    /// List this language's posts.
    Serve(String),
    /// The default language: its pages are at the root, so the prefixed URL redirects there.
    Root,
    /// Not a site language: a 404, as `/xx/tag/x` always was.
    Unlisted,
}

fn lang_choice(s: &Settings, lang: Option<&str>) -> Choice {
    match lang {
        None => Choice::Serve(s.lang.clone()),
        Some(l) if l == s.lang => Choice::Root,
        Some(l) if s.languages.iter().any(|x| x == l) => Choice::Serve(l.to_owned()),
        Some(_) => Choice::Unlisted,
    }
}

const HTML: &str = "text/html; charset=utf-8";

/// `/favicon.ico`: the owner's icon wherever it is (services that fetch only this file must see
/// it), else the mark. An https value that is no URL (`https://[`) passes the setting's rule but
/// cannot be a `Location`: the mark answers, and it is logged.
fn favicon(settings: &Settings) -> Outcome {
    let mark = || Outcome::TempRedirect(routes::ICON.to_owned());
    match settings.icon.as_deref() {
        Some(path) if path.starts_with('/') => Outcome::TempRedirect(path.to_owned()),
        Some(url) => match worker::Url::parse(url) {
            Ok(url) => Outcome::ExternalRedirect(url.into()),
            Err(e) => {
                warn(&format!("settings.bad_value key=site_icon detail={e}"));
                mark()
            }
        },
        None => mark(),
    }
}

/// `/search` with the query kept, for the default language's `/<lang>/search`.
fn search_redirect(query: &str) -> String {
    if query.is_empty() {
        return routes::SEARCH.to_owned();
    }
    let mut u = worker::Url::parse("http://host/").expect("constant URL");
    u.query_pairs_mut().append_pair("q", query);
    format!("{}?{}", routes::SEARCH, u.query().unwrap_or_default())
}

fn doc(content_type: &'static str, body: String) -> Outcome {
    Outcome::Page {
        status: 200,
        content_type,
        body,
        cacheable: true,
    }
}

/// Public URLs when the site has no configured origin: fixed, so every host serves the same
/// ids, and plainly not the real site, so the warning below gets noticed.
pub const UNSET_ORIGIN: &str = plumblog_render::UNSET_ORIGIN;

/// Posts' public URLs for webhook payloads, by the same origin and language rules as reader
/// pages. What [`PostUrls::url`] needs: the origin and default language, or `None` when the
/// settings could not be read (logged once, by [`post_urls`]).
pub struct PostUrls(Option<(String, String)>);

/// Reads the settings post URLs need, once: a cron run publishing many posts makes one
/// query for all of them, not one each (`webhooks::PUBLISH_FIXED`). 1 query.
pub async fn post_urls(store: &D1Store) -> PostUrls {
    match try_post_urls(store).await {
        Ok(urls) => urls,
        Err(e) => {
            warn(&format!(
                "webhook.post_url: settings unreadable ({e}); using {UNSET_ORIGIN}"
            ));
            PostUrls(None)
        }
    }
}

/// The reader settings (1 query): the stats rollup matches paths to posts by them.
///
/// # Errors
/// The settings read.
pub(crate) async fn settings(store: &D1Store) -> plumblog_model::Result<source::Settings> {
    Db(store).settings().await
}

/// [`post_urls`] for a caller that must not show placeholder links: the settings read's
/// error, for the caller to log and answer. 1 query.
///
/// # Errors
/// The settings read.
pub async fn try_post_urls(store: &D1Store) -> plumblog_model::Result<PostUrls> {
    let s = Db(store).settings().await?;
    Ok(PostUrls(Some((
        public_origin(&s).to_owned(),
        s.lang.clone(),
    ))))
}

impl PostUrls {
    /// The public URL of the post `slug` in `lang`.
    #[must_use]
    pub fn url(&self, lang: &str, slug: &str) -> String {
        match &self.0 {
            Some((origin, default)) => format!("{origin}{}", routes::post_in(lang, default, slug)),
            None => format!("{UNSET_ORIGIN}/{lang}{}", routes::post(slug)),
        }
    }
}

fn public_origin(settings: &Settings) -> &str {
    match settings.origin.as_deref().map(|o| o.trim_end_matches('/')) {
        Some(o) if !o.is_empty() => o,
        _ => {
            // Worker log, not the system log: this runs per page view (docs/ARCHITECTURE.md,
            // System log). Rendered pages are cached per content version, so it repeats only
            // once per page per version.
            warn(&format!(
                "settings.origin_missing: public URLs use {UNSET_ORIGIN}; set the site origin (blog setup writes it)"
            ));
            UNSET_ORIGIN
        }
    }
}

/// A Worker log warning. `console_warn!` only exists in wasm, so host tests print to stderr.
fn warn(line: &str) {
    #[cfg(target_arch = "wasm32")]
    worker::console_warn!("{line}");
    #[cfg(not(target_arch = "wasm32"))]
    {
        #[cfg(test)]
        WARNINGS.with(|w| w.borrow_mut().push(line.to_owned()));
        eprintln!("{line}");
    }
}

// The warnings this thread logged, for tests (each test runs on its own thread).
#[cfg(test)]
thread_local! {
    static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// One request's rendering context. Each page method returns `None` for "no such page".
struct Pages<'a, S> {
    src: &'a S,
    theme: Theme,
    /// Site and page facts in the default language; a post in another language swaps both.
    site: Site,
    info: PageInfo,
    per: usize,
    settings: &'a Settings,
    /// Cleared when part of the page fell back after a failed store read (comments).
    complete: Cell<bool>,
    /// Set when the theme's templates failed, so the error is told apart from a store one.
    theme_failed: &'a Cell<bool>,
    /// Which index pages the page's language has, from the settings read (none in a preview).
    footer: Option<IndexPresence>,
    /// The main and footer menus as read for the page's language (`None`: both empty, or not read).
    menu: RefCell<Option<menu::Read>>,
    /// Whether the menu was asked for in this request: it is read at most once, and only by a
    /// page that prints it (`ensure_menu`), so redirects, feeds and 404s pay nothing.
    menu_read: Cell<bool>,
    /// The same for every site language, read on demand by the pages that link other
    /// languages' index pages.
    all_presence: RefCell<Option<Vec<IndexPresence>>>,
}

type PageResult = std::result::Result<Option<String>, String>;

impl<S: ReaderSource> Pages<'_, S> {
    /// [`ReaderSource::index_presence`] for every site language, read once. A failed read is
    /// logged, links no other language and keeps the page out of the cache.
    async fn all_presence(&self) -> Vec<IndexPresence> {
        if let Some(found) = self.all_presence.borrow().as_ref() {
            return found.clone();
        }
        let found = match self.src.index_presence(&self.settings.languages).await {
            Ok(found) => found,
            Err(e) => {
                warn(&format!("index.presence_failed detail={e}"));
                self.complete.set(false);
                Vec::new()
            }
        };
        *self.all_presence.borrow_mut() = Some(found.clone());
        found
    }

    /// Reads the main and footer menus for the language the settings read answered the index
    /// presence for (the site language while in one language, where every address is
    /// unprefixed). Only while a menu is set: a query for their tags and one for their pages,
    /// each only when they have some (the default footer menu has neither). A failed read is
    /// logged, leaves both menus out and keeps the page out of the cache.
    async fn ensure_menu(&self) {
        if self.menu_read.replace(true) {
            return;
        }
        let s = self.settings;
        let (Some(footer), false) = (&self.footer, s.menu.is_empty() && s.footer_menu.is_empty())
        else {
            return;
        };
        let reps = self.settings.one_language();
        let lang = if reps {
            self.settings.lang.as_str()
        } else {
            footer.lang.as_str()
        };
        match menu::read(
            self.src,
            &self.settings.menu,
            &self.settings.footer_menu,
            lang,
            &self.settings.lang,
            reps,
        )
        .await
        {
            Ok(read) => *self.menu.borrow_mut() = Some(read),
            Err(e) => {
                warn(&format!("menu.read_failed detail={e}"));
                self.complete.set(false);
            }
        }
    }

    /// The main and footer menus of a page in `lang`, its own tag or post page marked current,
    /// linking the pages of `menu_lang` and labelled in `lang`. A page that did not read the
    /// menus (a 404, search, a preview) or renders in another language still gets the footer
    /// items that need no store read: index pages and links.
    fn navs(
        &self,
        (lang, menu_lang): (&str, &str),
        body: &Body<'_>,
        site: &Site,
    ) -> (Vec<NavItem>, Vec<NavItem>) {
        let read = self.menu.borrow();
        let read = read.as_ref().filter(|r| r.lang == menu_lang);
        let unread;
        let (main, footer) = if let Some(r) = read {
            (r.main.as_slice(), r.footer.as_slice())
        } else {
            unread = menu::unread(&self.settings.footer_menu);
            (&[][..], unread.as_slice())
        };
        let here = match body {
            Body::Tag { tag, .. } => Some(tag.url.as_str()),
            Body::Post { post, .. } => Some(post.url.as_str()),
            _ => None,
        };
        let label = |i| menu::index_label(&self.theme, lang, i);
        let links = menu::IndexLinks {
            indexes: &site.indexes,
            feed_url: &site.feed_url,
            label: &label,
        };
        let nav =
            |entries: &[menu::Entry]| menu::nav(entries, menu_lang, self.settings, here, &links);
        (nav(main), nav(footer))
    }

    /// The footer's links to the index pages of `lang` that have something to list. An
    /// unlisted language has none (its index pages are 404s).
    fn indexes(&self, lang: &str) -> SiteIndexes {
        let default = &self.settings.lang;
        let Some(row) = self
            .footer
            .as_ref()
            .filter(|r| r.lang == lang && self.settings.languages.iter().any(|l| l == lang))
        else {
            return SiteIndexes::default();
        };
        SiteIndexes {
            tags_url: row
                .tags_listed(default)
                .then(|| routes::taxon_index_in(routes::Taxon::Tag, lang, default)),
            series_url: row
                .series_listed()
                .then(|| routes::taxon_index_in(routes::Taxon::Series, lang, default)),
            archive_url: row
                .archive_listed(default)
                .then(|| routes::archive_index_in(lang, default)),
        }
    }

    /// Renders and logs locale keys the theme asked for but no locale has. Worker logs, not
    /// the system log: this happens while serving a page view, and the system log never
    /// writes per view (docs/ARCHITECTURE.md, System log).
    fn render(&self, body: &Body<'_>) -> std::result::Result<String, String> {
        let lang = match body {
            Body::Post { post, .. } => post.lang.as_str(),
            _ => self.info.lang.as_str(),
        };
        self.render_in(lang, body, &[])
    }

    /// [`Pages::render`] in `lang`: the page's `lang`/`dir`, UI text and feed links follow it.
    fn render_in(
        &self,
        lang: &str,
        body: &Body<'_>,
        alternates: &[Alternate],
    ) -> std::result::Result<String, String> {
        // A site in one language has one set of index pages and one menu: a translation shown
        // in its own language (`/zh-hant/<slug>`) links them too, labelled in its language.
        let menu_lang = if self.settings.one_language() {
            self.settings.lang.as_str()
        } else {
            lang
        };
        let indexes = self.indexes(menu_lang);
        let other = (lang != self.info.lang).then(|| {
            let mut site = site(self.settings, lang);
            site.touch_icon_url.clone_from(&self.site.touch_icon_url);
            // A language's home is its own: the site name links there, and so does the
            // Blog in the page's structured data.
            if matches!(body, Body::Home { .. }) {
                site.home_url = routes::lang_home(lang, 1);
            }
            (
                site,
                PageInfo {
                    lang: lang.to_owned(),
                    ..self.info.clone()
                },
            )
        });
        let (mut site, info) = other.unwrap_or_else(|| (self.site.clone(), self.info.clone()));
        site.indexes = indexes;
        (site.nav, site.footer_nav) = self.navs((lang, menu_lang), body, &site);
        // The original shown under another language's address (the not-translated page) names
        // the original as its canonical.
        let info = match body {
            Body::Post { post, .. } if post.lang != lang => PageInfo {
                canonical: format!("{}{}", info.origin, post.url),
                ..info
            },
            _ => info,
        };
        let report = self
            .theme
            .render_reporting_with(&site, &info, body, alternates)
            .map_err(|e| {
                self.theme_failed.set(true);
                err(e)
            })?;
        for (lang, key) in report.missing {
            warn(&format!("i18n.missing_key lang={lang} key={key}"));
        }
        for p in report.problems {
            warn(&p);
        }
        Ok(report.html)
    }

    /// Where page `n` of a listing starts, or `None` when that is past the offset cap: such a
    /// page is a 404 before any query runs.
    fn offset(&self, n: usize) -> Option<usize> {
        let offset = (n - 1).checked_mul(self.per)?;
        (offset < READER_MAX_OFFSET as usize).then_some(offset)
    }

    fn render_posts(&self, posts: &[StoredPost]) -> Vec<Post> {
        posts.iter().map(|p| self.to_render(p)).collect()
    }

    /// A stored post as the theme shows it: URLs follow the language rule (the default
    /// language at the root), and the hreflang alternates are its translations.
    fn to_render(&self, p: &StoredPost) -> Post {
        to_render(p, self.settings)
    }

    /// Page `n` of the home of `lang`: the default language's at `/`, another site
    /// language's at `/<lang>/`.
    async fn home(&self, lang: &str, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        let default = &self.settings.lang;
        let slice = self
            .list(
                if self.settings.one_language() {
                    Filter::Home(lang)
                } else {
                    Filter::NativeHome(lang)
                },
                offset,
                self.per,
            )
            .await
            .map_err(err)?;
        // Decided from the count: a page past the last one is a 404 (page 1 of an empty
        // site is the empty home).
        if n > 1 && offset >= slice.total {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        // Language versions of the home are linked from page 1 only: page 2 of one language
        // is not a translation of page 2 of another.
        let alternates = if n == 1 {
            self.home_alternates(lang).await
        } else {
            Vec::new()
        };
        let body = Body::Home {
            posts: &refs,
            older_url: (offset + slice.posts.len() < slice.total)
                .then(|| routes::home_in(lang, default, n + 1)),
            newer_url: (n > 1).then(|| routes::home_in(lang, default, n - 1)),
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(lang, &body, &alternates).map(Some)
    }

    /// The hreflang set of page 1 of the home of `lang`: the site languages that have a
    /// post (one batched query when the site lists more than one language). A failed read
    /// leaves the head without alternates and the page uncached.
    async fn home_alternates(&self, lang: &str) -> Vec<Alternate> {
        let others: Vec<String> = self
            .settings
            .languages
            .iter()
            .filter(|l| **l != self.settings.lang)
            .cloned()
            .collect();
        if others.is_empty() {
            return Vec::new();
        }
        match self.src.langs_with_posts(&others).await {
            Ok(with_posts) => home_alternates(self.settings, lang, &with_posts),
            Err(e) => {
                warn(&format!("home.alternates_failed lang={lang} detail={e}"));
                self.complete.set(false);
                Vec::new()
            }
        }
    }

    /// `/<lang>/search` in a listed language. A post stored with the slug `search` was served
    /// here before the search page took the address, and stays served when the request is no
    /// search (no `q`); the form, when there is no such post, is never cached (`form_only`).
    async fn lang_search(
        &self,
        search: &impl SearchSource,
        ext: &impl ExtSource,
        query: &str,
        lang: &str,
        form_only: &mut bool,
    ) -> PageResult {
        if query.is_empty()
            && let Some(html) = self.post(lang, "search", ext).await?
        {
            return Ok(Some(html));
        }
        *form_only = query.is_empty();
        self.search(search, query, lang).await
    }

    async fn post(&self, lang: &str, slug: &str, ext: &impl ExtSource) -> PageResult {
        let s = self.settings;
        // One language: the page is the group's representative, in the site's language chrome
        // (an original written elsewhere keeps the `lang` of its own text).
        if s.one_language() && lang == s.lang {
            // The group's other versions are read whatever `site_languages` holds: posts can
            // carry languages the setting does not list. A translation lives at
            // `/<lang>/<slug>`, linked as hreflang from here (1 indexed query, one row for a
            // post with no translation).
            let Some(n) = self.src.post_rep(lang, slug, true).await.map_err(err)? else {
                return Ok(None);
            };
            return self.post_page(n, lang, ext, None).await;
        }
        let Some(n) = self.src.post(lang, slug).await.map_err(err)? else {
            return Ok(None);
        };
        self.post_page(n, lang, ext, None).await
    }

    /// A feed, or the 404 of a language that has none.
    async fn feed_outcome(
        &self,
        path: &str,
        lang: Option<&str>,
        format: routes::FeedFormat,
    ) -> std::result::Result<Outcome, String> {
        match self.feed(self.settings, lang, format).await? {
            Some(body) => Ok(doc(format.content_type(), body)),
            None => self.missing(path).await,
        }
    }

    /// [`ReaderSource::posts`] plus the language labels' versions: one more query, only on a site
    /// that stores more than one language.
    async fn list(
        &self,
        filter: Filter<'_>,
        offset: usize,
        limit: usize,
    ) -> std::result::Result<source::Slice, plumblog_model::Error> {
        let mut slice = self.src.posts(filter, offset, limit).await?;
        if self.settings.stored_languages.len() > 1 {
            self.src.versions(&mut slice.posts).await?;
        }
        Ok(slice)
    }

    /// While off, `/<lang>/<slug>`: the group's own post goes to its one URL, the root; a
    /// translation is read here, in the site's chrome; anything else is a 404.
    async fn translation(
        &self,
        main: &str,
        lang: &str,
        slug: &str,
        path: &str,
        ext: &impl ExtSource,
    ) -> std::result::Result<Outcome, String> {
        let Some(rep) = self.src.rep_link(main, lang, slug).await.map_err(err)? else {
            return self.missing(path).await;
        };
        if (rep.0.as_str(), rep.1.as_str()) == (lang, slug) {
            return Ok(Outcome::Redirect(routes::post(&rep.1)));
        }
        let Some(n) = self.src.post_away(main, lang, slug).await.map_err(err)? else {
            return self.missing(path).await;
        };
        match self.post_page(n, main, ext, Some(&rep)).await? {
            Some(html) => {
                let mut out = doc(HTML, html);
                if let Outcome::Page { cacheable, .. } = &mut out {
                    *cacheable &= self.complete.get();
                }
                Ok(out)
            }
            None => self.missing(path).await,
        }
    }

    /// While `multilang` is off, a request whose path names a language other than the site's:
    /// the same page without the prefix, computed from the path (no `redirects` row). A post
    /// goes to its group's representative, or is a 404 when there is none. `None` for a path
    /// that is not such a request.
    async fn unprefixed(
        &self,
        route: &Route,
        path: &str,
        query: &str,
        ext: &impl ExtSource,
    ) -> std::result::Result<Option<Outcome>, String> {
        let main = self.settings.lang.as_str();
        // A word shaped like a language that the site never listed is not a prefix: the same
        // 404 as by_lang gives (a stored redirect may still answer), never a redirect home.
        let named = match route {
            Route::LangHome { lang, .. }
            | Route::LangFirstPage { lang }
            | Route::TaxonFirstPage { lang, .. }
            | Route::Tag {
                lang: Some(lang), ..
            }
            | Route::Series {
                lang: Some(lang), ..
            }
            | Route::Author {
                lang: Some(lang), ..
            }
            | Route::TaxonIndex {
                lang: Some(lang), ..
            }
            | Route::Search { lang: Some(lang) }
            | Route::Feed {
                lang: Some(lang), ..
            } => Some(lang.as_str()),
            _ => None,
        };
        let unlisted = named
            .is_some_and(|l| l != main && !self.settings.stored_languages.iter().any(|s| s == l));
        let to = match route {
            Route::LangHome { lang, page } if lang != main => {
                // `/abc/` may be a post `abc` with a trailing slash: the main language's, or
                // a representative written in another language.
                if *page == 1
                    && (self.src.post_exists(main, lang).await.map_err(err)?
                        || self
                            .src
                            .post_rep(main, lang, false)
                            .await
                            .map_err(err)?
                            .is_some())
                {
                    routes::post(lang)
                } else if unlisted {
                    // `/zz/` is `/zz` with a slash, as stored redirects spell it.
                    return self.missing(path.trim_end_matches('/')).await.map(Some);
                } else {
                    routes::home_page(*page)
                }
            }
            _ if unlisted => return self.missing(path).await.map(Some),
            Route::LangFirstPage { lang } if lang != main => routes::home_page(1),
            Route::Tag {
                lang: Some(l),
                slug,
                page,
            } if l != main => routes::tag_in(main, main, slug, *page),
            Route::Series {
                lang: Some(l),
                slug,
                page,
            } if l != main => routes::series_in(main, main, slug, *page),
            Route::Author {
                lang: Some(l),
                slug,
                page,
            } if l != main => routes::author_in(main, main, slug, *page),
            Route::TaxonFirstPage { kind, lang, slug } if lang != main => match kind {
                routes::Taxon::Tag => routes::tag_in(main, main, slug, 1),
                routes::Taxon::Series => routes::series_in(main, main, slug, 1),
                routes::Taxon::Author => routes::author_in(main, main, slug, 1),
            },
            Route::TaxonIndex {
                kind,
                lang: Some(l),
            } if l != main => routes::taxon_index_in(*kind, main, main),
            Route::Search { lang: Some(l) } if l != main => search_redirect(query),
            Route::Feed {
                lang: Some(l),
                format,
            } if l != main => routes::feed(None, *format),
            Route::Post {
                lang: Some(l),
                slug,
            } if l != main => {
                return self.translation(main, l, slug, path, ext).await.map(Some);
            }
            _ => return Ok(None),
        };
        Ok(Some(Outcome::Redirect(to)))
    }

    /// The post page of `n`, in `page_lang`'s chrome (the post's own language, except on a
    /// not-translated page).
    ///
    /// `away`: the group's representative `(lang, slug)` when this is a translation read at
    /// `/<lang>/<slug>` while off: its own URL, the representative linked at the root, and no
    /// comment form (comments live on the representative's page).
    async fn post_page(
        &self,
        n: source::Neighbours,
        page_lang: &str,
        ext: &impl ExtSource,
        away: Option<&(String, String)>,
    ) -> PageResult {
        let slug = n.post.slug.as_str();
        let mut post = self.to_render(&n.post);
        if let Some(rep) = away {
            post.url = routes::post_in(&n.post.lang, &self.settings.lang, slug);
            for t in &mut post.translations {
                if (t.lang.as_str(), t.url.as_str())
                    == (
                        rep.0.as_str(),
                        routes::post_in(&rep.0, &self.settings.lang, &rep.1).as_str(),
                    )
                {
                    t.url = routes::post(&rep.1);
                }
            }
        }
        post.media = n.media;
        self.relink_unlisted(&mut post, &n.post).await?;
        let older = n.older.as_ref().map(|p| self.to_render(p));
        let newer = n.newer.as_ref().map(|p| self.to_render(p));
        // Comments are for posts: a static page shows no form (the comment route refuses it),
        // so it reads none. A failed read shows the post without its comments rather than
        // failing the page; the page is then not cached (see `complete`).
        let comments = if n.post.is_page || away.is_some() {
            None
        } else {
            match ext.comments(&n.post, &self.settings.lang).await {
                // The form posts where the post is served: `/<slug>` while off.
                Ok(c) => c.map(|mut c| {
                    if self.settings.one_language() {
                        c.action_url = format!(
                            "{}/comments",
                            self.settings.post_url(&n.post.lang, &n.post.slug)
                        );
                    }
                    c
                }),
                Err(e) => {
                    warn(&format!("comments.read_failed slug={slug} detail={e}"));
                    self.complete.set(false);
                    None
                }
            }
        };
        post.related = n
            .related
            .iter()
            .map(|r| RelatedPost {
                title: r.title.clone(),
                url: self.settings.post_url(&r.lang, &r.slug),
                lang: r.lang.clone(),
                published_at: r.published_at,
            })
            .collect();
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            page_lang,
            &Body::Post {
                post: &post,
                prev: older.as_ref(),
                next: newer.as_ref(),
                comments: comments.as_ref(),
            },
            &[],
        )
        .map(Some)
    }

    /// Tag and series routes: the page of a listed language, the root form's redirect for the
    /// default language, a 404 for any other prefix.
    async fn taxon_route(
        &self,
        route: Route,
        ext: &impl ExtSource,
    ) -> std::result::Result<Step, String> {
        let s = self.settings;
        let (kind, lang, slug, page, first) = match route {
            Route::Tag { lang, slug, page } => (routes::Taxon::Tag, lang, slug, page, false),
            Route::Series { lang, slug, page } => (routes::Taxon::Series, lang, slug, page, false),
            Route::Author { lang, slug, page } => (routes::Taxon::Author, lang, slug, page, false),
            Route::TaxonFirstPage { kind, lang, slug } => (kind, Some(lang), slug, 1, true),
            Route::TaxonIndex { kind, lang } => return self.index_route(kind, lang, ext).await,
            // A post path (the default language's own `/<lang>/` form is handled by the router).
            Route::Post { lang, slug } => {
                let l = lang.as_deref().unwrap_or(&s.lang);
                return Ok(Step::Page(self.post(l, &slug, ext).await?));
            }
            _ => return Ok(Step::Page(None)),
        };
        let url = |l: &str, n| match kind {
            routes::Taxon::Tag => routes::tag_in(l, &s.lang, &slug, n),
            routes::Taxon::Series => routes::series_in(l, &s.lang, &slug, n),
            routes::Taxon::Author => routes::author_in(l, &s.lang, &slug, n),
        };
        Ok(match lang_choice(s, lang.as_deref()) {
            // `/<lang>/.../page/1` is the page without it.
            Choice::Serve(l) if first => Step::Redirect(url(&l, 1)),
            Choice::Serve(l) => Step::Page(match kind {
                routes::Taxon::Tag => self.tag(&l, &slug, page).await?,
                routes::Taxon::Series => self.series(&l, &slug, page).await?,
                routes::Taxon::Author => self.author(&l, &slug, page).await?,
            }),
            Choice::Root => Step::Root(url(&s.lang, page)),
            Choice::Unlisted => Step::Page(None),
        })
    }

    /// A post in a language the site does not list is still served at `/<lang>/<slug>`, but
    /// that language has no tag or series pages (they would be 404s). Its tags and series
    /// link to the default language's pages when those have posts, else show as plain text
    /// (an empty `url`; the theme prints no link).
    async fn relink_unlisted(
        &self,
        post: &mut Post,
        stored: &StoredPost,
    ) -> std::result::Result<(), String> {
        let s = self.settings;
        // One language: the post is a representative, so its taxon pages (the site
        // language's, linked by `to_render`) list it; nothing to check.
        if s.one_language() || s.languages.contains(&stored.lang) {
            return Ok(());
        }
        let root = std::slice::from_ref(&s.lang);
        for (link, t) in post.tags.iter_mut().zip(&stored.tags) {
            let found = match self.src.tag(&t.slug).await.map_err(err)? {
                Some(tag) => !self
                    .src
                    .tag_langs(&tag, root)
                    .await
                    .map_err(err)?
                    .is_empty(),
                None => false,
            };
            link.url = if found {
                routes::tag_in(&s.lang, &s.lang, &t.slug, 1)
            } else {
                String::new()
            };
        }
        // No author query for this rare case: the byline names the author without a link.
        if let Some(a) = post.author.as_mut() {
            a.url = String::new();
        }
        if let (Some(r), Some(sp)) = (post.series.as_mut(), stored.series.as_ref()) {
            let found = match self.src.series(&sp.slug).await.map_err(err)? {
                Some(x) => !self
                    .src
                    .series_langs(&x, root)
                    .await
                    .map_err(err)?
                    .is_empty(),
                None => false,
            };
            r.url = if found {
                routes::series_in(&s.lang, &s.lang, &sp.slug, 1)
            } else {
                String::new()
            };
        }
        Ok(())
    }

    /// Page `n` of the tag `slug` in `lang`: each translation group once (its `lang` post,
    /// else its original). A tag with no post in `lang` is a 404, not a page of fallbacks.
    async fn tag(&self, lang: &str, slug: &str, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        let Some(tag) = self.src.tag(slug).await.map_err(err)? else {
            return Ok(None);
        };
        let slice = self
            .list(
                if self.settings.one_language() {
                    Filter::Tag(&tag, lang)
                } else {
                    Filter::NativeTag(&tag, lang)
                },
                offset,
                self.per,
            )
            .await
            .map_err(err)?;
        // A page of fallback rows only (no post of `lang` matches) is a 404, as before.
        if slice.posts.is_empty() || (slice.in_lang == 0 && !self.settings.one_language()) {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let default = &self.settings.lang;
        let link = Link {
            name: tag.name.clone(),
            url: routes::tag_in(lang, default, &tag.slug, 1),
        };
        let alternates = if n == 1 {
            let with = self
                .src
                .tag_langs(&tag, &self.settings.languages)
                .await
                .map_err(|e| self.alternates_failed("tag", lang, &e));
            self.taxon_alternates(lang, with, |l| routes::tag_in(l, default, &tag.slug, 1))
        } else {
            Vec::new()
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Tag {
                tag: &link,
                posts: &refs,
                older_url: (offset + slice.posts.len() < slice.total)
                    .then(|| routes::tag_in(lang, default, slug, n + 1)),
                newer_url: (n > 1).then(|| routes::tag_in(lang, default, slug, n - 1)),
            },
            &alternates,
        )
        .map(Some)
    }

    /// The archive pages: a year (paged) or the list of years. While `multilang` is off there is
    /// one archive at the root; `by_lang` has one per site language (`/<lang>/archive`), each
    /// of its own posts, a 404 when it has none. A language the site does not list, and the
    /// default language's prefixed form, behave as for the tag index.
    async fn archive_route(
        &self,
        r: Route,
        ext: &impl ExtSource,
    ) -> std::result::Result<Step, String> {
        let s = self.settings;
        let (lang, year, page, first) = match r {
            Route::Archive { lang, year, page } => (lang, Some(year), page, false),
            Route::ArchiveFirstPage { lang, year } => (lang, Some(year), 1, true),
            Route::ArchiveIndex { lang } => (lang, None, 1, false),
            _ => return Ok(Step::Page(None)),
        };
        let url = |l: &str| match year {
            Some(y) => routes::archive_in(l, &s.lang, y, page),
            None => routes::archive_index_in(l, &s.lang),
        };
        let serve = match lang_choice(s, lang.as_deref()) {
            Choice::Root if first => {
                return Ok(Step::Root(routes::archive_in(
                    &s.lang,
                    &s.lang,
                    year.unwrap_or(0),
                    1,
                )));
            }
            Choice::Root => return Ok(Step::Root(url(&s.lang))),
            Choice::Serve(l) if first => {
                return Ok(Step::Redirect(routes::archive_in(
                    &l,
                    &s.lang,
                    year.unwrap_or(0),
                    1,
                )));
            }
            Choice::Serve(l) => l,
            // Not a site language: `/<seg>/archive` is a post path as before; deeper paths 404.
            Choice::Unlisted => {
                return Ok(Step::Page(match (lang, year) {
                    (Some(l), None) => self.post(&l, "archive", ext).await?,
                    _ => None,
                }));
            }
        };
        // A post stored at `/<lang>/archive` before the archive was per language is still
        // served there.
        if year.is_none()
            && lang.is_some()
            && let Some(html) = self.post(&serve, "archive", ext).await?
        {
            return Ok(Step::Page(Some(html)));
        }
        Ok(Step::Page(match year {
            Some(y) => self.archive(&serve, y, page).await?,
            None => self.archive_index(&serve).await?,
        }))
    }

    /// Page `n` of the author page `slug` in `lang`: the author's published posts, each
    /// translation group once (its `lang` post, else its original), newest first. An author
    /// with none in `lang` (or no such author) is a 404, not a page of fallbacks. A disabled
    /// author's page works: their posts stay published. Only the display name and slug are
    /// ever read.
    async fn author(&self, lang: &str, slug: &str, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        let Some(author) = self.src.author(slug).await.map_err(err)? else {
            return Ok(None);
        };
        let slice = self
            .list(
                if self.settings.one_language() {
                    Filter::Author(&author, lang)
                } else {
                    Filter::NativeAuthor(&author, lang)
                },
                offset,
                self.per,
            )
            .await
            .map_err(err)?;
        // A page of fallback rows only (no post of `lang` matches) is a 404, as before.
        if slice.posts.is_empty() || (slice.in_lang == 0 && !self.settings.one_language()) {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let default = &self.settings.lang;
        let link = Link {
            name: author.name.clone(),
            url: routes::author_in(lang, default, &author.slug, 1),
        };
        let alternates = if n == 1 {
            let with = self
                .src
                .author_langs(&author, &self.settings.languages)
                .await
                .map_err(|e| self.alternates_failed("author", lang, &e));
            self.taxon_alternates(lang, with, |l| {
                routes::author_in(l, default, &author.slug, 1)
            })
        } else {
            Vec::new()
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Author {
                author: &link,
                posts: &refs,
                older_url: (offset + slice.posts.len() < slice.total)
                    .then(|| routes::author_in(lang, default, slug, n + 1)),
                newer_url: (n > 1).then(|| routes::author_in(lang, default, slug, n - 1)),
            },
            &alternates,
        )
        .map(Some)
    }

    /// Page `n` of the series `slug` in `lang`, in reading order; like [`Pages::tag`], none in
    /// `lang` is a 404.
    async fn series(&self, lang: &str, slug: &str, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        let Some(series) = self.src.series(slug).await.map_err(err)? else {
            return Ok(None);
        };
        let slice = self
            .list(
                if self.settings.one_language() {
                    Filter::Series(&series, lang)
                } else {
                    Filter::NativeSeries(&series, lang)
                },
                offset,
                self.per,
            )
            .await
            .map_err(err)?;
        // A page of fallback rows only (no post of `lang` matches) is a 404, as before.
        if slice.posts.is_empty() || (slice.in_lang == 0 && !self.settings.one_language()) {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let default = &self.settings.lang;
        let link = Link {
            name: series.title.clone(),
            url: routes::series_in(lang, default, &series.slug, 1),
        };
        let alternates = if n == 1 {
            let with = self
                .src
                .series_langs(&series, &self.settings.languages)
                .await
                .map_err(|e| self.alternates_failed("series", lang, &e));
            self.taxon_alternates(lang, with, |l| {
                routes::series_in(l, default, &series.slug, 1)
            })
        } else {
            Vec::new()
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Series {
                series: &link,
                description: &series.description,
                posts: &refs,
                prev_url: (n > 1).then(|| routes::series_in(lang, default, slug, n - 1)),
                next_url: (offset + slice.posts.len() < slice.total)
                    .then(|| routes::series_in(lang, default, slug, n + 1)),
            },
            &alternates,
        )
        .map(Some)
    }

    /// Logs a failed language lookup and leaves the page uncached, without alternates.
    fn alternates_failed(&self, what: &str, lang: &str, e: &impl std::fmt::Display) {
        warn(&format!("{what}.alternates_failed lang={lang} detail={e}"));
        self.complete.set(false);
    }

    /// The hreflang set of page 1 of a tag or series page: the site languages that have posts
    /// in it (`with`, from one query); empty on a failed read.
    fn taxon_alternates(
        &self,
        lang: &str,
        with: std::result::Result<Vec<String>, ()>,
        url: impl Fn(&str) -> String,
    ) -> Vec<Alternate> {
        with.map_or_else(
            |()| Vec::new(),
            |with| taxon_alternates(&self.settings.lang, lang, &with, url),
        )
    }

    async fn archive(&self, lang: &str, year: i32, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        // Paged like home: storage work per request stays bounded however busy a year was.
        let filter = if self.settings.one_language() {
            Filter::YearReps(year, &self.settings.lang, self.settings.zone)
        } else {
            Filter::NativeYear(year, lang, self.settings.zone)
        };
        let slice = self.list(filter, offset, self.per).await.map_err(err)?;
        if slice.posts.is_empty() {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let default = &self.settings.lang;
        let years = self
            .archive_years(lang)
            .await?
            .into_iter()
            .map(|y| Link {
                name: y.to_string(),
                url: routes::archive_in(lang, default, y, 1),
            })
            .collect();
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Archive {
                year,
                posts: &refs,
                years,
                older_url: (offset + slice.posts.len() < slice.total)
                    .then(|| routes::archive_in(lang, default, year, n + 1)),
                newer_url: (n > 1).then(|| routes::archive_in(lang, default, year, n - 1)),
            },
            &[],
        )
        .map(Some)
    }

    /// The years the archive of `lang` lists, newest first: its own posts' while `by_lang`, the
    /// representatives' while off.
    async fn archive_years(&self, lang: &str) -> std::result::Result<Vec<i32>, String> {
        if self.settings.one_language() {
            self.src
                .years(self.settings.reps(), self.settings.zone)
                .await
                .map_err(err)
        } else {
            Ok(self
                .src
                .year_counts_native(lang, self.settings.zone)
                .await
                .map_err(err)?
                .into_iter()
                .map(|y| y.year)
                .collect())
        }
    }

    /// `/tag`, `/series` and their `/<lang>` forms: the default language's page, the root
    /// form's redirect for the default language spelled out, a 404 for an unlisted language.
    /// A post stored under the same address before the index pages (`/series`, `/vi/tag`)
    /// is still served.
    async fn index_route(
        &self,
        kind: routes::Taxon,
        lang: Option<String>,
        ext: &impl ExtSource,
    ) -> std::result::Result<Step, String> {
        let s = self.settings;
        let slug = routes::taxon_index_in(kind, "", "")
            .trim_start_matches('/')
            .to_owned();
        let serve = match lang_choice(s, lang.as_deref()) {
            Choice::Root => {
                return Ok(Step::Root(routes::taxon_index_in(kind, &s.lang, &s.lang)));
            }
            Choice::Serve(l) => l,
            // Served as a post path (or a 404) as before.
            Choice::Unlisted => {
                return Ok(Step::Page(match lang {
                    Some(l) => self.post(&l, &slug, ext).await?,
                    None => None,
                }));
            }
        };
        // `/tag` is router-owned, so no post can be there; the others may be. The settings read
        // already says whether one is (`footer`): the lookup is made only without that answer.
        let taken = self
            .footer
            .as_ref()
            .filter(|f| f.lang == serve)
            .map(|f| match kind {
                routes::Taxon::Tag => f.taken.tag,
                // Authors have no index page: the route never builds one.
                routes::Taxon::Series | routes::Taxon::Author => f.taken.series,
            });
        if (lang.is_some() || kind == routes::Taxon::Series)
            && taken.unwrap_or(true)
            && let Some(html) = self.post(&serve, &slug, ext).await?
        {
            return Ok(Step::Page(Some(html)));
        }
        Ok(Step::Page(self.taxon_index(kind, &serve).await?))
    }

    /// Every tag or series with published posts in `lang`, alphabetical (case-insensitive),
    /// each with its post count. Nothing to list is a 404, never an empty page.
    async fn taxon_index(&self, kind: routes::Taxon, lang: &str) -> PageResult {
        if kind == routes::Taxon::Author {
            return Ok(None); // no author index exists; the arms below treat it as series
        }
        let default = &self.settings.lang;
        // One more than the cap, to know it was reached.
        let mut found = match kind {
            routes::Taxon::Tag => {
                self.src
                    .tag_index(lang, INDEX_MAX + 1, self.settings.one_language())
                    .await
            }
            routes::Taxon::Series | routes::Taxon::Author => {
                self.src
                    .series_index(lang, INDEX_MAX + 1, self.settings.one_language())
                    .await
            }
        }
        .map_err(err)?;
        if found.is_empty() {
            return Ok(None);
        }
        if found.len() > INDEX_MAX {
            // The store answers most used first, so what is cut is the rarest.
            warn(&format!(
                "index.cut kind={} lang={lang} shown={INDEX_MAX}",
                kind.segment_name()
            ));
            found.truncate(INDEX_MAX);
        }
        found.sort_by_cached_key(|e| {
            (
                fold(&e.name),
                e.name.to_lowercase(),
                e.name.clone(),
                e.slug.clone(),
            )
        });
        let items: Vec<IndexItem> = found
            .into_iter()
            .map(|e| IndexItem {
                url: match kind {
                    routes::Taxon::Tag => routes::tag_in(lang, default, &e.slug, 1),
                    routes::Taxon::Series | routes::Taxon::Author => {
                        routes::series_in(lang, default, &e.slug, 1)
                    }
                },
                name: e.name,
                description: e.description,
                count: e.count,
            })
            .collect();
        // hreflang needs the other languages' answers (a second read), a one-language site none.
        let with: Vec<String> = if self.settings.languages.len() < 2 {
            Vec::new()
        } else {
            self.all_presence()
                .await
                .into_iter()
                .filter(|r| match kind {
                    routes::Taxon::Tag => r.tags_listed(default),
                    routes::Taxon::Series | routes::Taxon::Author => r.series_listed(),
                })
                .map(|r| r.lang)
                .collect()
        };
        let alternates = taxon_alternates(default, lang, &with, |l| {
            routes::taxon_index_in(kind, l, default)
        });
        let body = match kind {
            routes::Taxon::Tag => Body::TagIndex { items: &items },
            routes::Taxon::Series | routes::Taxon::Author => Body::SeriesIndex { items: &items },
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(lang, &body, &alternates).map(Some)
    }

    /// `/archive` and `/<lang>/archive`: the years with posts, newest first, each with its
    /// count. While `by_lang` the years and counts are `lang`'s own posts, and the page links
    /// the other languages' archives as hreflang like the tag index; off, there is one page.
    async fn archive_index(&self, lang: &str) -> PageResult {
        let default = &self.settings.lang;
        let counts = if self.settings.one_language() {
            self.src
                .year_counts(self.settings.reps(), self.settings.zone)
                .await
        } else {
            self.src.year_counts_native(lang, self.settings.zone).await
        }
        .map_err(err)?;
        let years: Vec<YearItem> = counts
            .into_iter()
            .map(|y| YearItem {
                year: y.year,
                url: routes::archive_in(lang, default, y.year, 1),
                count: y.count,
            })
            .collect();
        if years.is_empty() {
            return Ok(None);
        }
        let with: Vec<String> = if self.settings.one_language() || self.settings.languages.len() < 2
        {
            Vec::new()
        } else {
            self.all_presence()
                .await
                .into_iter()
                .filter(|r| r.archive_listed(default))
                .map(|r| r.lang)
                .collect()
        };
        let alternates = taxon_alternates(default, lang, &with, |l| {
            routes::archive_index_in(l, default)
        });
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(lang, &Body::ArchiveIndex { years: &years }, &alternates)
            .map(Some)
    }

    /// `/<default lang>/...` has one URL, the root. A stored redirect from the prefixed URL (a
    /// renamed post or author) answers directly, so it is one hop, not two; else the root.
    async fn root_or_stored(
        &self,
        path: &str,
        root: String,
    ) -> std::result::Result<Outcome, String> {
        Ok(match self.redirect(path).await? {
            Some(to) => Outcome::Stored(to),
            None => Outcome::Redirect(root),
        })
    }

    /// The site language `path` is under (`/vi/khong-co`), else the default: the language of
    /// the 404 page and of its suggestions.
    fn path_lang(&self, path: &str) -> String {
        let first = path.trim_start_matches('/').split('/').next();
        match lang_choice(self.settings, first) {
            Choice::Serve(l) if first.is_some() => l,
            _ => self.settings.lang.clone(),
        }
    }

    /// Where a stored redirect sends `path`, for a path that has no page. One indexed read
    /// that also says whether the target has a row of its own. Automatic rows are stored as
    /// `/<lang>/<slug>`, owner rows as given; a root URL matches either spelling. A target
    /// with a row is a chain or a loop (rows from before chains were collapsed on write): it
    /// is never followed, the 404 stays. A target that is no site path, or is the request
    /// itself, is refused the same way.
    async fn redirect(&self, path: &str) -> std::result::Result<Option<String>, String> {
        // Rows are stored encoded with upper hex (`plumblog_store::normalize_from`).
        let encoded = plumblog_model::slug::encode_path(path);
        let path = encoded.as_str();
        let default = &self.settings.lang;
        let mut found = self.src.redirect(path, default).await.map_err(err)?;
        let mut from = path.to_owned();
        // One language: a post renamed in another language left `/<lang>/<old>`, and its
        // address is now `/<old>`, so the root form looks under each stored language too.
        if found.is_none()
            && self.settings.one_language()
            && let Some((_, slug)) = post_key(default, path).filter(|(l, _)| l == default)
        {
            let slug = plumblog_model::slug::encode_path(&slug);
            for l in self
                .settings
                .stored_languages
                .iter()
                .filter(|l| *l != default)
            {
                let under = format!("/{l}/{slug}");
                found = self.src.redirect(&under, default).await.map_err(err)?;
                if found.is_some() {
                    from = under;
                    break;
                }
            }
        }
        let Some(hit) = found else {
            return Ok(None);
        };
        let path = from.as_str();
        let to = hit.to;
        if hit.refused {
            warn(&format!("redirect.loop from={path:?} last={to:?}"));
            return Ok(None);
        }
        if !followable(&to, path) {
            return Ok(None);
        }
        // One language: a target `/<lang>/<slug>` is that post's representative, at its root URL.
        if self.settings.one_language()
            && let Some((l, slug)) = post_key(default, &to).filter(|(l, _)| l != default)
            && let Some(rep) = self.src.rep_link(default, &l, &slug).await.map_err(err)?
            // A translation is its own page; only a group's own post is the root.
            && (rep.0.as_str(), rep.1.as_str()) == (l.as_str(), slug.as_str())
        {
            return Ok(Some(routes::post(&rep.1)));
        }
        // The default language's `/<lang>/...` has one URL, the root: skip the second hop.
        let root = other_spelling(default, &to);
        Ok(Some(
            if to.starts_with(&format!("/{default}/")) && root != to {
                root
            } else {
                to
            },
        ))
    }

    /// The 404 page in `lang`, suggesting that language's own newest posts (`by_lang`).
    async fn not_found(&self, lang: &str) -> std::result::Result<String, String> {
        // The home order leads with pinned posts, but "recent" means newest by date: read a few
        // more, sort by date, keep the newest (holds while a site pins at most that many more).
        let mut recent = self
            .list(
                if self.settings.one_language() {
                    Filter::Home(&self.settings.lang)
                } else {
                    Filter::NativeHome(lang)
                },
                0,
                2 * NOT_FOUND_SUGGESTIONS,
            )
            .await
            .map_err(err)?;
        recent
            .posts
            .sort_by_key(|p| std::cmp::Reverse(p.published_at));
        recent.posts.truncate(NOT_FOUND_SUGGESTIONS);
        let posts = self.render_posts(&recent.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        self.render_in(lang, &Body::NotFound { recent: &refs }, &[])
    }

    async fn not_found_page(&self, lang: String) -> std::result::Result<Outcome, String> {
        Ok(Outcome::Page {
            status: 404,
            content_type: HTML,
            body: self.not_found(&lang).await?,
            cacheable: true,
        })
    }
}

/// The stored post behind the reader page `/<slug>` (`lang` `None`) or `/<lang>/<slug>` and
/// whether readers may comment on it now, for the comment route. Only what the page shows
/// takes comments: a published post, the default language at the root only. While `multilang`
/// is off the root serves each group's representative, in whatever language, and there is no
/// other form. 2 queries.
///
/// # Errors
/// A store read, as a detail for the log.
pub(crate) async fn comment_target<S: PostStore + SettingsStore + ReaderStore>(
    store: &S,
    lang: Option<&str>,
    slug: &str,
) -> std::result::Result<Option<(plumblog_model::PostId, bool)>, String> {
    let settings = reader_db::parse_settings(&store.all_settings().await.map_err(err)?);
    if lang == Some(settings.lang.as_str()) {
        return Ok(None);
    }
    let found = if settings.one_language() {
        match lang {
            Some(_) => None,
            None => store
                .reader_post_rep(&settings.lang, slug)
                .await
                .map_err(err)?
                .map(|r| r.post),
        }
    } else {
        store
            .find_post(lang.unwrap_or(&settings.lang), slug)
            .await
            .map_err(err)?
    };
    let Some(post) = found else {
        return Ok(None);
    };
    if post.status != PostStatus::Published || post.kind != PostKind::Post {
        return Ok(None);
    }
    let site = comment::site_enabled(store).await.map_err(err)?;
    Ok(Some((post.id, comment::is_open(site, &post))))
}

/// The hreflang set of page 1 of the home of `lang` (site-relative), the same in a page head
/// and in the sitemap: the default language's home and every other site language's that has
/// a post (`with_posts`), this page first, then `x-default` = `/`. Empty when no other home
/// exists, or when this page is an empty language's own (nothing points to an empty home).
fn home_alternates(s: &Settings, lang: &str, with_posts: &[String]) -> Vec<Alternate> {
    let homes: Vec<&str> = std::iter::once(s.lang.as_str())
        .chain(with_posts.iter().map(String::as_str))
        .collect();
    if homes.len() < 2 || !homes.contains(&lang) {
        return Vec::new();
    }
    let alt = |l: &str| Alternate {
        lang: l.to_owned(),
        url: routes::home_in(l, &s.lang, 1),
    };
    let mut all = vec![alt(lang)];
    all.extend(homes.iter().filter(|l| **l != lang).map(|l| alt(l)));
    all.push(Alternate {
        lang: "x-default".to_owned(),
        url: routes::home_page(1),
    });
    all
}

/// The hreflang set of a tag or series page (site-relative): its versions in the languages
/// that have posts (`with`, listed order), this page first, then `x-default` = the default
/// language's when it has posts. Empty when only one language has the page.
fn taxon_alternates(
    default: &str,
    lang: &str,
    with: &[String],
    url: impl Fn(&str) -> String,
) -> Vec<Alternate> {
    if with.len() < 2 || !with.iter().any(|l| l == lang) {
        return Vec::new();
    }
    let alt = |l: &str| Alternate {
        lang: l.to_owned(),
        url: url(l),
    };
    let mut all = vec![alt(lang)];
    all.extend(with.iter().filter(|l| *l != lang).map(|l| alt(l)));
    if with.iter().any(|l| l == default) {
        all.push(Alternate {
            lang: "x-default".to_owned(),
            url: url(default),
        });
    }
    all
}

/// Site facts for a page in `lang`: its feed links are that language's feeds.
fn site(s: &Settings, lang: &str) -> Site {
    let feed_lang = (lang != s.lang).then_some(lang);
    Site {
        title: s.title.clone(),
        description: s.description.clone(),
        default_lang: s.lang.clone(),
        home_url: "/".to_owned(),
        search_url: Some(routes::search_in(lang, &s.lang)),
        feed_url: routes::feed(feed_lang, routes::FeedFormat::Atom),
        rss_url: routes::feed(feed_lang, routes::FeedFormat::Rss),
        json_feed_url: routes::feed(feed_lang, routes::FeedFormat::Json),
        image_url: s.image.clone(),
        author: None,
        icon_url: s.icon.clone().unwrap_or_else(|| routes::ICON.to_owned()),
        // Needs the theme's colors: `route` sets it.
        touch_icon_url: None,
        footer: s.footer.clone(),
        zone: s.zone,
        day_only: s.anonymous,
        nav: Vec::new(),
        footer_nav: Vec::new(),
        indexes: SiteIndexes::default(),
        languages: if s.languages.len() < 2 {
            Vec::new()
        } else {
            s.languages
                .iter()
                .map(|l| plumblog_render::SiteLanguage {
                    lang: l.clone(),
                    home_url: routes::home_in(l, &s.lang, 1),
                })
                .collect()
        },
        mark_languages: !s.one_language(),
    }
}

fn to_render(p: &StoredPost, settings: &Settings) -> Post {
    let default_lang = settings.lang.as_str();
    // One language: every taxon page is the site language's, which lists this post.
    let taxon_lang = if settings.one_language() {
        default_lang
    } else {
        p.lang.as_str()
    };
    Post {
        url: settings.post_url(&p.lang, &p.slug),
        title: p.title.clone(),
        lang: p.lang.clone(),
        published_at: p.published_at,
        pinned: p.pinned,
        excerpt: p.excerpt.clone(),
        body: p.body.clone(),
        tags: p
            .tags
            .iter()
            .map(|t| Link {
                name: t.name.clone(),
                url: routes::tag_in(taxon_lang, default_lang, &t.slug, 1),
            })
            .collect(),
        cover: p.cover.clone(),
        thumb: None,
        media: std::collections::BTreeMap::default(),
        // Filled by the post page, which knows the site's languages.
        notices: Vec::new(),
        translations: p
            .translations
            .iter()
            .map(|(lang, slug)| plumblog_render::Alternate {
                lang: lang.clone(),
                url: routes::post_in(lang, default_lang, slug),
            })
            .collect(),
        related: Vec::new(),
        series: p.series.as_ref().map(|s| plumblog_render::SeriesRef {
            name: s.title.clone(),
            url: routes::series_in(taxon_lang, default_lang, &s.slug, 1),
            position: s.position,
        }),
        // The author page of the post's own language has this post, so it exists: except in an
        // unlisted language, which has no author pages (`relink_unlisted` clears the link).
        author: p.author.as_ref().map(|a| plumblog_render::AuthorRef {
            name: a.name.clone(),
            url: routes::author_in(taxon_lang, default_lang, &a.slug, 1),
        }),
    }
}

#[cfg(test)]
mod author_tests;
#[cfg(test)]
mod docs_tests;
#[cfg(test)]
mod folder_tests;
#[cfg(test)]
mod footer_menu_tests;
#[cfg(test)]
mod index_tests;
#[cfg(test)]
mod locales_tests;
#[cfg(test)]
mod menu_items_tests;
#[cfg(test)]
mod menu_tests;
#[cfg(test)]
mod off_tests;
#[cfg(test)]
mod options_tests;
#[cfg(test)]
mod package_tests;
#[cfg(test)]
mod reader_tests;
#[cfg(test)]
mod redirect_tests;
#[cfg(test)]
mod search_tests;
#[cfg(any(test, feature = "contract-tests"))]
pub mod seed;
#[cfg(test)]
mod slug_tests;
#[cfg(test)]
mod switcher_tests;
#[cfg(test)]
mod taxon_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
use tests as tests_support;
