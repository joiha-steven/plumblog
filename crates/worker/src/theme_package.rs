//! A theme installed into R2 and made active without a deploy (issue #456; docs/ARCHITECTURE.md,
//! Theme and plugin packages). `site.theme_package` names it; pages read that column with the
//! content version (`SiteStore::site_head`, no other query) and [`select`] it per request.
//! The isolate keeps one value and what it gave, so a request costs one string compare; only a
//! new value is parsed, read from R2 and loaded (an activation or a rollback: one read each,
//! and memory holds one installed theme). A document that is missing or does not load renders
//! the embedded default and logs `theme.package_invalid` once per value; a failed read is
//! retried on a later request.
//!
//! The selection is per isolate, and requests interleave at awaits: a request that overlaps an
//! activation may render with the theme the other one selected. Its page goes under the key of
//! the content version it read, which the activation bumped, so no later request reads it.
//!
//! Its files (`/_pkg/theme/...`) are served by crates/worker/js/packages.mjs `serveAsset`,
//! without wasm, from the edge cache once seen.

use crate::d1::D1Store;
use crate::theme_runtime::{self, LogKind, log, log_once};
use plumblog_model::package_store::{PackageKind, ThemeRef};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_render::{PushedTheme, Theme};
use plumblog_store::SiteStore;
use std::cell::RefCell;
use std::rc::Rc;
use worker::Env;

/// An installed theme that loaded.
pub struct Loaded {
    pub theme: Theme,
    /// `-p<hash16>`: lives for the isolate, as pushed themes' tags do.
    pub tag: &'static str,
    /// Built while the reader text asset was not in (`theme_runtime::load_theme`): its pages
    /// in those languages are never cached, and [`select`] loads it again once the asset is.
    pub partial: bool,
}

/// R2 bucket of packages (`plumblog_model::package_store`).
pub const BUCKET: &str = "MEDIA";

thread_local! {
    /// The `site.theme_package` value this isolate settled on and what it gave (`None` once
    /// refused and logged). A request whose site row names the same value costs one compare.
    static SLOT: RefCell<Option<(String, Option<Rc<Loaded>>)>> = const { RefCell::new(None) };
}

/// The installed theme the latest [`select`] chose, if one loaded.
pub fn selected() -> Option<Rc<Loaded>> {
    SLOT.with(|s| s.borrow().as_ref().and_then(|(_, l)| l.clone()))
}

/// Chooses the installed theme named by `value` (`site.theme_package`), or none. Only a new
/// value is parsed, read from R2 and loaded.
pub async fn select(value: Option<&str>) {
    let Some(value) = value else {
        SLOT.with(|s| *s.borrow_mut() = None);
        return;
    };
    if SLOT.with(|s| {
        s.borrow()
            .as_ref()
            .is_some_and(|(v, l)| v == value && !stale(l.as_deref()))
    }) {
        return;
    }
    match read(value).await {
        Read::Settled(l) => SLOT.with(|s| *s.borrow_mut() = Some((value.to_owned(), l))),
        Read::Failed => SLOT.with(|s| {
            let mut s = s.borrow_mut();
            // A stale copy of this value stays: it renders (its pages in the asset's languages
            // still uncached), and the next request reads again. A new value that failed
            // renders the default; the next request tries again.
            if s.as_ref().is_none_or(|(v, _)| v != value) {
                *s = None;
            }
        }),
    }
}

/// Whether `loaded` lacks the reader asset's languages that have come in since: loading it
/// again (one R2 read) gives it them, and replaces the partial copy in memory.
fn stale(loaded: Option<&Loaded>) -> bool {
    loaded.is_some_and(|l| l.partial) && crate::reader_locales::loaded().is_some()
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

/// What reading a value gave: the theme, or `None` refused and logged; or a failed read.
enum Read {
    Settled(Option<Rc<Loaded>>),
    Failed,
}

fn refuse(value: &str, detail: &str) -> Read {
    log(&format!(
        "theme.package_invalid package={value} detail={detail}; using the default theme"
    ));
    Read::Settled(None)
}

/// The installed theme `value` names, read from R2.
async fn read(value: &str) -> Read {
    let Some(r) = ThemeRef::parse(PackageKind::Theme, value) else {
        return refuse(value, "not <author>/<name>@<version>#<hash16>");
    };
    // Outside a Worker (native tests) there is no R2 to read.
    let Some(env) = theme_runtime::env() else {
        return Read::Failed;
    };
    match fetch(&env, &r).await {
        Ok(Some(json)) => match load(&r, &json) {
            Ok(l) => {
                log(&format!("theme.package_loaded package={value}"));
                Read::Settled(Some(Rc::new(l)))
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
            Read::Failed
        }
    }
}

/// Parses and loads an installed theme's document.
pub(crate) fn load(r: &ThemeRef, json: &str) -> std::result::Result<Loaded, String> {
    let doc = PushedTheme::parse(json, &r.id.name)?;
    if !doc.hash.starts_with(&r.hash16) {
        return Err(format!("document hash {} is not {}", doc.hash, r.hash16));
    }
    let (theme, partial) = theme_runtime::load_theme(&r.id.name, &doc, &r.assets_url())?;
    Ok(Loaded {
        theme,
        partial,
        // Leaked: 18 bytes per load, one load per activation this isolate meets.
        tag: Box::leak(r.tag().into_boxed_str()),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::source;
    use plumblog_render::THEME_API;
    use std::collections::BTreeMap;

    const HASH: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

    fn doc() -> String {
        let mut t = PushedTheme {
            kind: None,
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
        let r = ThemeRef::parse(PackageKind::Theme, "steven/paper@1.0.0#a1b2c3d4e5f60718").unwrap();
        let l = load(&r, &doc()).unwrap();
        assert_eq!(l.tag, "-pa1b2c3d4e5f60718");
        assert!(
            l.theme
                .css()
                .contains("/_pkg/theme/steven/paper/1.0.0-a1b2c3d4e5f60718/fonts/"),
            "fonts from the installed theme's own URL"
        );
        // Another hash, another name: refused.
        let other =
            ThemeRef::parse(PackageKind::Theme, "steven/paper@1.0.0#0000000000000000").unwrap();
        assert!(load(&other, &doc()).err().unwrap().contains("hash"));
        let renamed =
            ThemeRef::parse(PackageKind::Theme, "steven/ink@1.0.0#a1b2c3d4e5f60718").unwrap();
        assert!(load(&renamed, &doc()).is_err());
    }

    #[test]
    fn a_malformed_value_is_refused_without_a_read_and_settled() {
        futures_lite_block(select(Some("not a reference")));
        assert!(selected().is_none());
        assert!(SLOT.with(|s| matches!(&*s.borrow(), Some((v, None)) if v == "not a reference")));
        // No value: nothing selected, nothing kept.
        futures_lite_block(select(None));
        assert!(SLOT.with(|s| s.borrow().is_none()));
    }

    #[test]
    fn a_failed_reload_of_a_stale_theme_keeps_it() {
        use crate::reader_locales::{ReaderLocales, set_test_langs, set_test_loaded};
        const VALUE: &str = "steven/paper@1.0.0#a1b2c3d4e5f60718";
        set_test_langs(Some(&["en", "vi", "ja"]));
        // Loaded while the reader asset was not in: partial.
        let l = load(&ThemeRef::parse(PackageKind::Theme, VALUE).unwrap(), &doc()).unwrap();
        assert!(l.partial);
        SLOT.with(|s| *s.borrow_mut() = Some((VALUE.to_owned(), Some(Rc::new(l)))));
        // The asset came in, so the copy is stale; the reload's read fails (no R2 natively,
        // as a transient error would in a Worker).
        let asset: &'static ReaderLocales =
            Box::leak(Box::new(ReaderLocales::parse("{}").unwrap()));
        set_test_loaded(Some(asset));
        futures_lite_block(select(Some(VALUE)));
        let kept = selected().expect("the partial theme still renders, not the default");
        assert!(kept.partial, "and its pages stay uncached");
        // A different value that fails to read renders the default, as before.
        futures_lite_block(select(Some("steven/ink@1.0.0#a1b2c3d4e5f60718")));
        assert!(selected().is_none());
        set_test_loaded(None);
        set_test_langs(None);
        SLOT.with(|s| *s.borrow_mut() = None);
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
