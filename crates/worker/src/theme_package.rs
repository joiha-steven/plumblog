//! A theme and plugins installed into R2 and made active without a deploy (issue #456;
//! docs/ARCHITECTURE.md, Theme and plugin packages). `site.theme_package` and
//! `site.plugin_packages` name them; pages read both with the content version
//! (`SiteStore::site_head`, no other query) and [`select`] them per request.
//! The isolate keeps one pair of values and what it gave, so a request costs one compare; only
//! a new pair is parsed, read from R2 and loaded (an activation or a rollback: one read per
//! document, and memory holds one built theme). A theme document that is missing or does not
//! load falls back to the pushed or embedded theme and logs `theme.package_invalid` once per
//! pair; a failed theme read is retried on a later request. Plugins: `crate::plugin_package`.
//!
//! The selection is per isolate, and requests interleave at awaits: a request that overlaps an
//! activation may render with the packages the other one selected. Its page goes under the key
//! of the content version it read, which the activation bumped, so no later request reads it.
//!
//! Their files (`/_pkg/...`) are served by crates/worker/js/packages.mjs `serveAsset`, without
//! wasm, from the edge cache once seen.

use crate::d1::D1Store;
use crate::plugin_package::{self, Fetch, Set};
use crate::theme_runtime::{self, LogKind, log, log_once};
use plumblog_model::package_store::{PackageKind, PackageRef, ThemeRef};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_render::{Plugin, PushedTheme, Theme};
use plumblog_store::SiteStore;
use std::cell::RefCell;
use std::rc::Rc;
use worker::Env;

/// What an installed package pair gave: an installed theme, or the pushed or embedded one with
/// installed plugins.
pub struct Loaded {
    pub theme: Theme,
    /// `-p<hash16>` for an installed theme (lives for the isolate, as pushed themes' tags do),
    /// else the base theme's own tag: the plugin set needs none (`content_version` covers it).
    pub tag: &'static str,
    /// Built while the reader text asset was not in (`theme_runtime::load_theme`): its pages
    /// in those languages are never cached, and [`select`] loads it again once the asset is.
    pub partial: bool,
    /// The theme is the installed one (not the pushed or embedded one under plugins).
    pub installed: bool,
    /// An installed plugin's read failed, or the pushed theme under them is not loaded yet:
    /// the page lacks part of the set, so it is never cached (`Choice::complete`), and the
    /// next [`select`] reads again.
    pub incomplete: bool,
}

/// R2 bucket of packages (`plumblog_model::package_store`).
pub const BUCKET: &str = "MEDIA";

/// `site.theme_package` and `site.plugin_packages`.
type Pair = (Option<String>, Option<String>);

thread_local! {
    /// The pair this isolate settled on and what it gave (`None`: nothing installed loaded,
    /// the pushed or embedded theme renders). A request whose site row names the same pair
    /// costs one compare.
    static SLOT: RefCell<Option<(Pair, Option<Rc<Loaded>>)>> = const { RefCell::new(None) };
    /// The pair whose refusals were logged: a re-read (stale or incomplete) logs them no more.
    static LOGGED: RefCell<Option<Pair>> = const { RefCell::new(None) };
}

/// The installed theme or plugin set the latest [`select`] chose, if one loaded.
pub fn selected() -> Option<Rc<Loaded>> {
    SLOT.with(|s| s.borrow().as_ref().and_then(|(_, l)| l.clone()))
}

/// Whether the chosen set lacks a package it names (a failed read): its pages are not cached.
pub fn incomplete() -> bool {
    selected().is_some_and(|l| l.incomplete)
}

fn same(pair: &Pair, theme: Option<&str>, plugins: Option<&str>) -> bool {
    pair.0.as_deref() == theme && pair.1.as_deref() == plugins
}

/// Chooses what `theme` (`site.theme_package`) and `plugins` (`site.plugin_packages`) name.
/// Only a new pair is parsed, read from R2 and loaded; both NULL is the pushed or embedded
/// theme with no work at all. True when the theme's read failed (worth trying again), as
/// opposed to a document that was refused: the update smoke keeps an update on the first.
pub async fn select(theme: Option<&str>, plugins: Option<&str>) -> bool {
    if theme.is_none() && plugins.is_none() {
        SLOT.with(|s| *s.borrow_mut() = None);
        return false;
    }
    let env = theme_runtime::env();
    let read = |r: PackageRef| -> std::pin::Pin<Box<dyn Future<Output = _>>> {
        let env = env.clone();
        Box::pin(async move {
            match env {
                Some(env) => fetch(&env, &r).await,
                // Outside a Worker (native tests) there is no R2 to read.
                None => Err("no R2 outside a Worker".to_owned()),
            }
        })
    };
    select_with(theme, plugins, &read).await
}

/// [`select`], reading documents through `fetch`.
pub(crate) async fn select_with(
    theme: Option<&str>,
    plugins: Option<&str>,
    fetch: Fetch<'_>,
) -> bool {
    if theme.is_none() && plugins.is_none() {
        SLOT.with(|s| *s.borrow_mut() = None);
        return false;
    }
    if SLOT.with(|s| {
        s.borrow()
            .as_ref()
            .is_some_and(|(p, l)| same(p, theme, plugins) && !reload(l.as_deref()))
    }) {
        return false;
    }
    let pair = (theme.map(str::to_owned), plugins.map(str::to_owned));
    let quiet = LOGGED.with(|l| l.borrow().as_ref() == Some(&pair));
    let got = read(theme, plugins, fetch, quiet).await;
    LOGGED.with(|l| *l.borrow_mut() = Some(pair.clone()));
    match got {
        Read::Settled(l) => {
            SLOT.with(|s| *s.borrow_mut() = Some((pair, l)));
            false
        }
        Read::Failed => SLOT.with(|s| {
            let mut s = s.borrow_mut();
            // A stale copy of this pair stays: it renders (its pages in the asset's languages
            // still uncached), and the next request reads again. A new pair that failed
            // renders the pushed or embedded theme; the next request tries again.
            if s.as_ref().is_none_or(|(p, _)| *p != pair) {
                *s = None;
            }
            true
        }),
    }
}

/// Whether `loaded` must be read again: it lacks a package whose read failed, or the reader
/// asset's languages that have come in since (reading it again gives it them, and replaces
/// the copy in memory).
fn reload(loaded: Option<&Loaded>) -> bool {
    loaded.is_some_and(|l| l.incomplete || (l.partial && crate::reader_locales::loaded().is_some()))
}

/// [`theme_runtime::prepare`], then [`select`] from a fresh read of the site row: for
/// renders that do not read the content version (search, the draft preview, icons, options,
/// the Plugins API).
pub async fn prepare(env: &Env, store: &D1Store) -> &'static str {
    theme_runtime::prepare(env).await;
    match store.site_head().await {
        Ok(h) => {
            select(h.theme_package.as_deref(), h.plugin_packages.as_deref()).await;
            crate::pages::year::tag_at(h.this_year, crate::pages::year::now_ms())
        }
        // The previous choice stands; pages of this request may use a stale theme. No year:
        // every date keeps its year, which is never wrong.
        Err(e) => {
            log(&format!("theme.package_read_failed detail={e}"));
            ""
        }
    }
}

/// What reading a pair gave: what to render (`None`: nothing installed loaded), or a failed
/// theme read.
enum Read {
    Settled(Option<Rc<Loaded>>),
    Failed,
}

fn refuse(value: &str, detail: &str, quiet: bool) {
    if !quiet {
        log(&format!(
            "theme.package_invalid package={value} detail={detail}; using the pushed or \
             default theme"
        ));
    }
}

/// The pair's documents, read from R2, built into one theme.
async fn read(theme: Option<&str>, plugins: Option<&str>, fetch: Fetch<'_>, quiet: bool) -> Read {
    let doc = match theme {
        None => None,
        Some(value) => match read_theme(value, fetch, quiet).await {
            Some(d) => d,
            None => return Read::Failed,
        },
    };
    let set = plugin_package::read(plugins, fetch, quiet).await;
    Read::Settled(build(doc.as_ref(), &set, quiet).map(Rc::new))
}

/// An installed theme's reference and parsed document.
type Doc = (ThemeRef, PushedTheme);

/// The installed theme's document: `Some(None)` refused (logged), `None` a failed read.
async fn read_theme(value: &str, fetch: Fetch<'_>, quiet: bool) -> Option<Option<Doc>> {
    let Some(r) = ThemeRef::parse(PackageKind::Theme, value) else {
        refuse(value, "not <author>/<name>@<version>#<hash16>", quiet);
        return Some(None);
    };
    let detail = match fetch(r.clone()).await {
        Ok(Some(json)) => match parse(&r, &json) {
            Ok(doc) => return Some(Some((r, doc))),
            Err(e) => e,
        },
        Ok(None) => format!("{} is missing", r.doc_key()),
        Err(e) => {
            log_once(
                LogKind::PackageFetchFailed,
                &format!(
                    "theme.package_fetch_failed package={value} detail={e}; pushed or default \
                     theme for this request"
                ),
            );
            return None;
        }
    };
    refuse(value, &detail, quiet);
    Some(None)
}

/// The theme pages render with: the installed theme with the installed plugins, else (none or
/// refused) the pushed or embedded one with them; `None` when nothing installed is left, so
/// the pushed or embedded theme renders exactly as with no packages.
fn build(doc: Option<&Doc>, set: &Set, quiet: bool) -> Option<Loaded> {
    if let Some((r, doc)) = doc {
        match with_or_without(set, quiet, |p| load_parsed(r, doc, p)) {
            Ok(mut l) => {
                l.incomplete = set.incomplete;
                return Some(l);
            }
            Err(e) => refuse(&r.value(), &e, quiet),
        }
    }
    if set.is_empty() && !set.incomplete {
        return None;
    }
    with_or_without(set, quiet, |p| {
        let (theme, partial, tag) = theme_runtime::with_plugins(p)?;
        Ok(Loaded {
            theme,
            tag,
            partial,
            installed: false,
            incomplete: set.incomplete || theme_runtime::pushed_pending(),
        })
    })
    .map_err(|e| log(&format!("plugin.package_base_failed detail={e}")))
    .ok()
}

/// `load` with the set's plugins. A build that fails only with them never takes the theme
/// down, nor the good plugins with it: the base is tried alone (its own failure is the error,
/// no plugin is blamed), then the plugins are added one at a time in the set's order, each
/// one whose build fails left out and logged. At most `len + 2` builds, on failure only.
fn with_or_without(
    set: &Set,
    quiet: bool,
    load: impl Fn(Vec<Plugin>) -> Result<Loaded, String>,
) -> Result<Loaded, String> {
    if set.is_empty() {
        return load(Vec::new());
    }
    if let Ok(l) = load(set.plugins()) {
        return Ok(l);
    }
    let mut best = load(Vec::new())?;
    let mut kept = Vec::new();
    for i in 0..set.len() {
        kept.push(i);
        match load(set.plugins_at(&kept)) {
            Ok(l) => best = l,
            Err(e) => {
                kept.pop();
                if !quiet {
                    log(&format!(
                        "plugin.package_invalid package={} detail={e}; pages render without it",
                        set.ref_at(i)
                    ));
                }
            }
        }
    }
    Ok(best)
}

/// Parses an installed theme's document and checks its hash.
fn parse(r: &ThemeRef, json: &str) -> Result<PushedTheme, String> {
    let doc = PushedTheme::parse(json, &r.id.name)?;
    if !doc.hash.starts_with(&r.hash16) {
        return Err(format!("document hash {} is not {}", doc.hash, r.hash16));
    }
    Ok(doc)
}

/// Loads an installed theme's document with `plugins` installed beside the bundled ones.
fn load_parsed(r: &ThemeRef, doc: &PushedTheme, plugins: Vec<Plugin>) -> Result<Loaded, String> {
    let (theme, partial) =
        theme_runtime::load_theme_with(&r.id.name, doc, &r.assets_url(), plugins)?;
    Ok(Loaded {
        theme,
        partial,
        installed: true,
        incomplete: false,
        // Leaked: 18 bytes per load, one load per activation this isolate meets.
        tag: Box::leak(r.tag().into_boxed_str()),
    })
}

/// The document's text: `Ok(None)` when absent; an error when unreadable or too large.
pub(crate) async fn fetch(env: &Env, r: &PackageRef) -> Result<Option<String>, String> {
    let bucket = env
        .bucket(BUCKET)
        .map_err(|e| format!("{BUCKET} binding: {e}"))?;
    crate::subrequests::count();
    let Some(obj) = bucket
        .get(r.doc_key())
        .execute()
        .await
        .map_err(|e| format!("get: {e}"))?
    else {
        return Ok(None);
    };
    if obj.size() > MAX_DOCUMENT as u64 {
        return Err(format!("{} bytes, over {MAX_DOCUMENT}", obj.size()));
    }
    let body = obj.body().ok_or("no body")?;
    body.text()
        .await
        .map(Some)
        .map_err(|e| format!("read: {e}"))
}

#[cfg(test)]
mod tests;
