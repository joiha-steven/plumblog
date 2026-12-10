//! Rendering entry points: live pages, tests and the preview draft.

use super::db::{Db, ExtSource};
use super::routes::Route;
use super::search::SearchSource;
use super::source::ReaderSource;
use super::{Outcome, RenderError, SEARCH_CACHE_CONTROL, configured, route};
use super::{cache, readiness, routes, script_policy, source};
use crate::d1::D1Store;
use crate::keys;
use plumblog_i18n::{Catalog, Key};
use plumblog_render::Theme;
use worker::{Headers, Response, Result, console_error};

/// The `q` of a request the search page answers live (never cached by wasm; entry.mjs may keep
/// it under the query's key, see `live`), else `None`: `/search` always, `/<lang>/search` only
/// with a `q` parameter, so one without it can still serve a post stored with the slug `search`. `?q=` is a search even when empty; a blank keeps `route` from
/// reading it as "no q".
pub(super) fn live_search_query(url: &worker::Url, path: &str) -> Option<String> {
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
pub(super) async fn live<S: ExtSource + SearchSource>(
    src: &impl ReaderSource,
    db: &S,
    (origin, path, query): (&str, &str, &str),
    year: &'static str,
) -> Result<Response> {
    let choice = crate::theme_runtime::choose(year);
    let (outcome, tag) = match render_or_default(&choice, src, db, path, query).await {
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
    let (body, _) = script_policy::prepare(path, content_type, body, &h)?;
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
pub(super) async fn render_or_default<S: ExtSource + SearchSource>(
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
    let mut out = render_with_ready(base, choice.fixed(), src, db, db, path, query).await?;
    if let Outcome::Page { cacheable, .. } = &mut out {
        *cacheable = false;
    }
    Ok((out, None))
}

/// Plain-text 500 from the core locale, for when the theme or the data cannot produce a page.
pub(super) fn failure(detail: &str) -> Response {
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
        &crate::theme_runtime::choose(""),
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
    let mut out = render_with_ready(&base, choice.fixed(), src, ext, search, path, query).await?;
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
    render_with_ready(
        base,
        Fixed { ready, year: "" },
        src,
        ext,
        search,
        path,
        query,
    )
    .await
}

/// What a request fixed before rendering (`theme_runtime::Choice::fixed`): whether the reader
/// locale asset was loaded, and the year tag of its version read (`year::tag_at`).
#[derive(Clone, Copy)]
pub struct Fixed {
    pub ready: bool,
    pub year: &'static str,
}

/// [`render_with`] for a `base` chosen when `ready` was read (`theme_runtime::choose`): the
/// asset may have loaded since, which does not make a page built without it cacheable.
///
/// # Errors
/// A storage or template failure, as a detail for the log.
pub async fn render_with_ready(
    base: &Theme,
    fixed: Fixed,
    src: &impl ReaderSource,
    ext: &impl ExtSource,
    search: &impl SearchSource,
    path: &str,
    query: &str,
) -> std::result::Result<Outcome, RenderError> {
    let (theme, complete) = configured(base, ext).await.map_err(RenderError::Other)?;
    let Fixed { ready, year } = fixed;
    let probe = readiness::Probe {
        year,
        ..readiness::Probe::default()
    };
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
