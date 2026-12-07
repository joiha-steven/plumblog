//! A theme installed into R2 and made active without a deploy (issue #456; docs/ARCHITECTURE.md,
//! Theme and plugin packages). `site.theme_package` names it; pages read that column with the
//! content version (`SiteStore::site_head`, no other query) and [`select`] it per request.
//! Its document is read from R2 once per isolate and kept with the one before it, so a
//! rollback never refetches and memory stays bounded. A document that is missing or does not
//! load renders the embedded default and logs `theme.package_invalid` once; a failed read is
//! retried on a later request.
//!
//! The selection is per isolate, and requests interleave at awaits: a request that overlaps an
//! activation may render with the theme the other one selected. Its page goes under the key of
//! the content version it read, which the activation bumped, so no later request reads it.

use crate::d1::D1Store;
use crate::theme_runtime::{self, LogKind, log, log_once};
use plumblog_model::package_store::{ThemeRef, blob_key};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_render::{PushedTheme, Theme};
use plumblog_store::SiteStore;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use worker::{Env, Headers, Request, Response, Result};

/// An installed theme that loaded.
pub struct Loaded {
    pub theme: Theme,
    /// `-p<hash16>`: lives for the isolate (see [`intern`]).
    pub tag: &'static str,
    /// Path below `assets/` to SHA-256: the only files its asset URL serves.
    pub assets: BTreeMap<String, String>,
}

/// Documents kept per isolate: the active theme and the one before it.
const KEEP: usize = 2;
/// R2 bucket of packages (`plumblog_model::package_store`).
pub const BUCKET: &str = "MEDIA";

/// A `site.theme_package` value and what it gave; `None` once refused (and logged).
type Slot = (String, Option<Rc<Loaded>>);

thread_local! {
    static CACHE: RefCell<Vec<Slot>> = const { RefCell::new(Vec::new()) };
    static SELECTED: RefCell<Option<Rc<Loaded>>> = const { RefCell::new(None) };
    static TAGS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// The installed theme the latest [`select`] chose, if one loaded.
pub fn selected() -> Option<Rc<Loaded>> {
    SELECTED.with(|s| s.borrow().clone())
}

/// Chooses the installed theme named by `value` (`site.theme_package`), or none.
pub async fn select(value: Option<&str>) {
    let chosen = match value {
        Some(v) => get(v).await,
        None => None,
    };
    SELECTED.with(|s| *s.borrow_mut() = chosen);
}

/// [`theme_runtime::prepare`], then [`select`] from a fresh read of the site row: for
/// renders that do not read the content version (search, the draft preview, icons, options).
pub async fn prepare(env: &Env, store: &D1Store) {
    theme_runtime::prepare(env).await;
    match store.site_head().await {
        Ok((_, value)) => select(value.as_deref()).await,
        // The previous choice stands; pages of this request may use a stale theme.
        Err(e) => log(&format!("theme.package_read_failed detail={e}")),
    }
}

/// A cache tag as a `&'static str`, as pushed themes' are. Leaked once per distinct installed
/// theme an isolate meets (18 bytes each): far less than one page.
fn intern(tag: String) -> &'static str {
    TAGS.with(|t| {
        let mut t = t.borrow_mut();
        if let Some(s) = t.iter().find(|s| **s == tag) {
            return *s;
        }
        let s: &'static str = Box::leak(tag.into_boxed_str());
        t.push(s);
        s
    })
}

/// What this isolate knows of a `site.theme_package` value.
enum Known {
    /// Never read (or forgotten): read it.
    No,
    /// Read: loaded, or refused and logged (`None`).
    Yes(Option<Rc<Loaded>>),
}

fn cached(value: &str) -> Known {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let Some(i) = c.iter().position(|(v, _)| v == value) else {
            return Known::No;
        };
        let slot = c.remove(i);
        let out = slot.1.clone();
        c.push(slot);
        Known::Yes(out)
    })
}

fn remember(value: &str, loaded: Option<Rc<Loaded>>) {
    remember_in(&CACHE, value, loaded);
}

fn remember_in(
    cache: &'static std::thread::LocalKey<RefCell<Vec<Slot>>>,
    value: &str,
    loaded: Option<Rc<Loaded>>,
) {
    cache.with(|c| {
        let mut c = c.borrow_mut();
        c.retain(|(v, _)| v != value);
        c.push((value.to_owned(), loaded));
        let over = c.len().saturating_sub(KEEP);
        c.drain(..over);
    });
}

fn refuse(value: &str, detail: &str) -> Option<Rc<Loaded>> {
    log(&format!(
        "theme.package_invalid package={value} detail={detail}; using the default theme"
    ));
    remember(value, None);
    None
}

/// The installed theme `value` names, from this isolate or R2; `None` when it cannot be used.
pub async fn get(value: &str) -> Option<Rc<Loaded>> {
    if let Known::Yes(hit) = cached(value) {
        return hit;
    }
    let Some(r) = ThemeRef::parse(value) else {
        return refuse(value, "not <author>/<name>@<version>#<hash16>");
    };
    // Outside a Worker (native tests) there is no R2 to read.
    let env = theme_runtime::env()?;
    match fetch(&env, &r).await {
        Ok(Some(json)) => match load(&r, &json) {
            Ok(l) => {
                let l = Rc::new(l);
                log(&format!("theme.package_loaded package={value}"));
                remember(value, Some(Rc::clone(&l)));
                Some(l)
            }
            Err(e) => refuse(value, &e),
        },
        Ok(None) => refuse(value, &format!("{} is missing", r.doc_key())),
        Err(e) => {
            log_once(
                LogKind::PackageFetchFailed,
                &format!(
                    "theme.package_fetch_failed package={value} detail={e}; default theme for \
                     this request"
                ),
            );
            None
        }
    }
}

/// Parses and loads an installed theme's document.
pub(crate) fn load(r: &ThemeRef, json: &str) -> std::result::Result<Loaded, String> {
    let doc = PushedTheme::parse(json, &r.id.name)?;
    if !doc.hash.starts_with(&r.hash16) {
        return Err(format!("document hash {} is not {}", doc.hash, r.hash16));
    }
    let theme = theme_runtime::load_theme(&r.id.name, &doc, &r.assets_url())?;
    Ok(Loaded {
        theme,
        tag: intern(r.tag()),
        assets: doc.assets,
    })
}

/// The document's text: `Ok(None)` when absent; an error when unreadable or too large.
async fn fetch(env: &Env, r: &ThemeRef) -> std::result::Result<Option<String>, String> {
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

fn not_found() -> Result<Response> {
    Ok(Response::empty()?.with_status(404))
}

/// `GET /_pkg/theme/<author>/<name>/<version>-<hash16>/<path>`: a file the installed theme's
/// document lists under `assets`, from its blob. Nothing else under the prefix is served, so no
/// URL reads an arbitrary R2 key. The bytes behind a URL never change: cached for a year.
pub async fn serve_asset(req: &Request, env: &Env) -> Result<Response> {
    theme_runtime::keep_env(env);
    let Some((r, file)) = ThemeRef::parse_asset_path(&req.path()) else {
        return not_found();
    };
    let Some(loaded) = get(&r.value()).await else {
        return not_found();
    };
    let Some(sha) = loaded.assets.get(&file) else {
        return not_found();
    };
    let etag = format!("\"{sha}\"");
    let h = Headers::new();
    let ct = plumblog_model::package_store::content_type(&file);
    h.set("content-type", ct.unwrap_or("application/octet-stream"))?;
    h.set("x-content-type-options", "nosniff")?;
    h.set("cache-control", "public, max-age=31536000, immutable")?;
    // An SVG or HTML file opened directly runs nothing and frames nothing.
    h.set(
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; sandbox",
    )?;
    h.set("etag", &etag)?;
    if req.headers().get("if-none-match")?.as_deref() == Some(etag.as_str()) {
        return Ok(Response::empty()?.with_status(304).with_headers(h));
    }
    crate::subrequests::count();
    let Some(obj) = env.bucket(BUCKET)?.get(blob_key(sha)).execute().await? else {
        log(&format!(
            "theme.package_file_missing package={} path={file} sha={sha}",
            r.value()
        ));
        return not_found();
    };
    let Some(body) = obj.body() else {
        return not_found();
    };
    Ok(Response::from_body(body.response_body()?)?.with_headers(h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::source;
    use plumblog_render::THEME_API;

    const HASH: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

    fn doc() -> String {
        let mut t = PushedTheme {
            api: THEME_API,
            name: "paper".into(),
            version: "1.0.0".into(),
            hash: HASH.into(),
            files: source::THEME_FILES
                .iter()
                .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
                .collect(),
            assets: BTreeMap::from([("x.css".to_owned(), "b".repeat(64))]),
        };
        let m = t.files["theme.toml.json"].replacen("\"name\":\"spring\"", "\"name\":\"paper\"", 1);
        t.files.insert("theme.toml.json".into(), m);
        t.to_json()
    }

    #[test]
    fn an_installed_theme_loads_with_its_versioned_asset_url_and_tag() {
        let r = ThemeRef::parse("steven/paper@1.0.0#a1b2c3d4e5f60718").unwrap();
        let l = load(&r, &doc()).unwrap();
        assert_eq!(l.tag, "-pa1b2c3d4e5f60718");
        assert_eq!(l.assets.len(), 1);
        assert!(
            l.theme
                .css()
                .contains("/_pkg/theme/steven/paper/1.0.0-a1b2c3d4e5f60718/fonts/"),
            "fonts from the installed theme's own URL"
        );
        // Another hash, another name: refused.
        let other = ThemeRef::parse("steven/paper@1.0.0#0000000000000000").unwrap();
        assert!(load(&other, &doc()).err().unwrap().contains("hash"));
        let renamed = ThemeRef::parse("steven/ink@1.0.0#a1b2c3d4e5f60718").unwrap();
        assert!(load(&renamed, &doc()).is_err());
    }

    #[test]
    fn tags_are_interned_once() {
        let a = intern("-p0123456789abcdef".into());
        let b = intern("-p0123456789abcdef".into());
        assert!(std::ptr::eq(a, b));
    }

    thread_local! {
        static TEST_CACHE: RefCell<Vec<Slot>> = const { RefCell::new(Vec::new()) };
    }

    #[test]
    fn the_isolate_keeps_only_the_last_two_documents() {
        for v in ["a", "b", "a", "c"] {
            remember_in(&TEST_CACHE, v, None);
        }
        let kept: Vec<String> =
            TEST_CACHE.with(|c| c.borrow().iter().map(|s| s.0.clone()).collect());
        assert_eq!(kept, ["a", "c"], "b was the least recent");
    }

    #[test]
    fn a_malformed_value_is_refused_without_a_read() {
        let got = futures_lite_block(get("not a reference"));
        assert!(got.is_none());
        assert!(matches!(cached("not a reference"), Known::Yes(None)));
    }

    /// Polls a future that never waits (no I/O happens on these paths).
    fn futures_lite_block<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        match f.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(v) => v,
            std::task::Poll::Pending => panic!("pending"),
        }
    }
}
