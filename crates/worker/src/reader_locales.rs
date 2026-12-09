//! Reader text of the languages the wasm does not embed (`locales_embed::EMBEDDED_LANGS`): one
//! static asset, `/_i18n/reader.json` (scripts/assemble-assets), fetched once per isolate by
//! [`load`]. Until it is in, pages in those languages are not cacheable ([`locales_ready`]) and
//! render with English text, so a failed fetch costs a slow, plain page, never a wrong cached one.

use crate::pages::source::{ALL_LANGS, CORE_LOCALES, EMBEDDED_LANGS};
use crate::theme_runtime::{Fetched, LogKind, fetch_asset, log_once};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Poll, Waker};
use worker::Env;

/// Where scripts/assemble-assets puts the document.
const ASSET_PATH: &str = "/_i18n/reader.json";

/// The parsed asset: JSON text by key, `core/<lang>`, `theme/<path>` or `plugin/<name>/<path>`
/// (`locales_embed::asset_json`). Flat, so one `BTreeMap<String, String>` parser, which the
/// pushed theme's loader already instantiates, reads it.
pub struct ReaderLocales {
    files: BTreeMap<String, String>,
}

/// Set once per isolate by [`load`]; never set on failure, so the next request retries.
static LOADED: OnceLock<ReaderLocales> = OnceLock::new();

#[cfg(test)]
thread_local! {
    /// Tests: the embedded languages [`embedded_lang`] reports on this thread.
    static TEST_EMBEDDED: std::cell::RefCell<Option<Vec<&'static str>>> =
        const { std::cell::RefCell::new(None) };
    /// Tests: the language list [`all_langs`] reports on this thread.
    static TEST_LANGS: std::cell::RefCell<Option<Vec<&'static str>>> =
        const { std::cell::RefCell::new(None) };
    /// Tests: the asset [`loaded`] reports on this thread.
    static TEST_LOADED: Cell<Option<&'static ReaderLocales>> = const { Cell::new(None) };
}

/// Tests: pretends the asset is in (`None`: the real state) on this thread.
#[cfg(test)]
pub fn set_test_loaded(r: Option<&'static ReaderLocales>) {
    TEST_LOADED.with(|t| t.set(r));
}

/// Tests: pretends the build has these languages on this thread. `None`, the default: the
/// embedded languages only, so a test that never loads the asset renders as before whatever
/// locale files the repository ships (the real list is `ALL_LANGS`).
#[cfg(test)]
pub fn set_test_langs(langs: Option<&[&'static str]>) {
    TEST_LANGS.with(|t| *t.borrow_mut() = langs.map(<[_]>::to_vec));
}

/// Tests: pretends these are the embedded languages (`None`: the real list) on this thread.
#[cfg(test)]
pub fn set_test_embedded(langs: Option<&[&'static str]>) {
    TEST_EMBEDDED.with(|t| *t.borrow_mut() = langs.map(<[_]>::to_vec));
}

/// Whether the wasm embeds the text of `lang` (or the nearest language of ours): a page in it
/// needs no asset.
pub fn embedded_lang(lang: &str) -> bool {
    #[cfg(test)]
    if let Some(l) = TEST_EMBEDDED.with(|t| t.borrow().clone()) {
        return plumblog_i18n::best_match(lang, &l).is_some();
    }
    plumblog_i18n::best_match(lang, EMBEDDED_LANGS).is_some()
}

/// Whether pages in any of `languages` cannot be cached yet: the theme lacks the asset's text
/// (not in, or a pushed theme built before it came) and one of them is not embedded.
pub fn waits_for(languages: &[String]) -> bool {
    // Only readiness matters here, which no year changes.
    waits_for_in(crate::theme_runtime::choose("").ready, languages)
}

/// Why a site in `languages` waits ([`waits_for`]), as one plain log line.
pub fn why_waiting(languages: &[String]) -> String {
    let beyond: Vec<&str> = languages
        .iter()
        .map(String::as_str)
        .filter(|l| !embedded_lang(l))
        .collect();
    let state = waiting_state(
        gave_up(),
        loaded().is_some(),
        crate::theme_runtime::rebuild_failed(),
    );
    format!(
        "the site's languages {} need the reader text {ASSET_PATH}, which {state}",
        beyond.join(",")
    )
}

fn waits_for_in(ready: bool, languages: &[String]) -> bool {
    !ready && !languages.iter().all(|l| embedded_lang(l))
}

/// The second half of [`why_waiting`]: what keeps the asset's languages uncached.
fn waiting_state(gave_up: bool, loaded: bool, rebuild_failed: bool) -> &'static str {
    if gave_up {
        "could not be loaded in this isolate (see i18n.reader_locales_failed); pre-rendering \
         resumes after the next deploy"
    } else if !loaded {
        "is not loaded yet; the next run tries again"
    } else if rebuild_failed {
        "is loaded, but rebuilding the pushed theme with it failed (see theme.pushed_invalid); \
         pre-rendering resumes after the next deploy"
    } else {
        "is loaded, but the theme was built before it came; the next request rebuilds it and \
         the next run goes on"
    }
}

/// Every language the build has a locale file for: what the admin offers.
pub fn langs() -> Vec<&'static str> {
    #[cfg(test)]
    return TEST_LANGS
        .with(|t| t.borrow().clone())
        .unwrap_or_else(|| EMBEDDED_LANGS.to_vec());
    #[cfg(not(test))]
    ALL_LANGS.to_vec()
}

/// Whether any language's reader text lives in the asset.
fn needs_asset() -> bool {
    langs().iter().any(|l| !EMBEDDED_LANGS.contains(l))
}

/// The asset, once [`load`] has fetched it.
pub fn loaded() -> Option<&'static ReaderLocales> {
    #[cfg(test)]
    if let Some(r) = TEST_LOADED.with(Cell::get) {
        return Some(r);
    }
    LOADED.get()
}

/// True when every language's text is at hand: the asset is in, or nothing lives in it.
/// A page built while this is false lacks some language's text and must not be cached.
pub fn locales_ready() -> bool {
    loaded().is_some() || !needs_asset()
}

/// Set when the asset cannot be had in this isolate (missing, too large, invalid): final,
/// never fetched again. Pages in the languages beyond the embedded ones then stay English and
/// uncached, and the log says so.
static GAVE_UP: AtomicBool = AtomicBool::new(false);

/// Whether a fetch of the asset is still worth making (a pre-render run budgets for it).
pub fn fetch_pending() -> bool {
    !locales_ready() && !GAVE_UP.load(Ordering::Relaxed)
}

/// Whether this isolate gave up on the asset (missing, too large, invalid): final.
pub fn gave_up() -> bool {
    GAVE_UP.load(Ordering::Relaxed)
}

/// What a fetch of the asset settled.
enum Settled {
    Loaded(ReaderLocales),
    /// Missing (404), too large or invalid: asking again gets the same answer.
    Final(String),
    /// A network or binding failure may pass: ask again on a later request.
    Retry(String),
}

fn settle(fetched: Fetched) -> Settled {
    match fetched {
        Fetched::Body(body) => match ReaderLocales::parse(&body) {
            Ok(r) => Settled::Loaded(r),
            Err(e) => Settled::Final(e),
        },
        Fetched::Missing => Settled::Final(format!("{ASSET_PATH} is not in the assets")),
        Fetched::TooLarge(n) => {
            Settled::Final(format!("{ASSET_PATH} is {n} bytes, over the limit"))
        }
        Fetched::NotText => Settled::Final(format!("{ASSET_PATH} is not UTF-8")),
        Fetched::Failed(e) => Settled::Retry(e),
    }
}

/// One fetch of the asset in flight. Requests that arrive while it runs wait for its answer
/// instead of each fetching the same ~65 KB and spending a subrequest of their own.
#[derive(Default)]
struct Flight {
    done: Cell<Option<bool>>,
    wakers: RefCell<Vec<Waker>>,
}

thread_local! {
    static FLIGHT: RefCell<Option<Rc<Flight>>> = const { RefCell::new(None) };
}

/// Held by the request that fetches. Dropped when it finishes or when its request is dropped
/// mid-fetch (the client left): the waiters then get `false` (try again) and never hang.
struct Lead(Rc<Flight>);

impl Drop for Lead {
    fn drop(&mut self) {
        if self.0.done.get().is_none() {
            self.0.done.set(Some(false));
        }
        FLIGHT.with(|f| *f.borrow_mut() = None);
        for w in self.0.wakers.borrow_mut().drain(..) {
            w.wake();
        }
    }
}

/// Runs `fetch` unless one is in flight, else waits for that one's answer.
async fn shared(fetch: impl Future<Output = bool>) -> bool {
    if let Some(flight) = FLIGHT.with(|f| f.borrow().clone()) {
        return std::future::poll_fn(|cx| {
            if let Some(done) = flight.done.get() {
                return Poll::Ready(done);
            }
            flight.wakers.borrow_mut().push(cx.waker().clone());
            Poll::Pending
        })
        .await;
    }
    let lead = Lead(Rc::default());
    FLIGHT.with(|f| *f.borrow_mut() = Some(Rc::clone(&lead.0)));
    let done = fetch.await;
    lead.0.done.set(Some(done));
    done
}

/// Fetches the asset once per isolate. True when there is nothing more to wait for: the asset
/// is in ([`locales_ready`]) or cannot be had (final, logged once, never fetched again). A
/// network failure is logged once per isolate and leaves nothing set: false, and the next
/// request tries again. Either way the request goes on: pages in the embedded languages need
/// nothing from it.
pub async fn load(env: &Env) -> bool {
    if locales_ready() || GAVE_UP.load(Ordering::Relaxed) {
        return true;
    }
    // Boxed: the fetch future is large, and every route that prepares a theme holds this one.
    shared(Box::pin(fetch_and_settle(env))).await
}

async fn fetch_and_settle(env: &Env) -> bool {
    let (problem, done) = match settle(fetch_asset(env, ASSET_PATH).await) {
        Settled::Loaded(r) => {
            // Two requests may race through the await; the first copy stands.
            let _ = LOADED.set(r);
            return true;
        }
        Settled::Final(e) => {
            GAVE_UP.store(true, Ordering::Relaxed);
            (e, true)
        }
        Settled::Retry(e) => (e, false),
    };
    log_once(
        LogKind::ReaderLocales,
        &format!(
            "i18n.reader_locales_failed detail={problem}; pages in other languages are English \
             and not cached in this isolate"
        ),
    );
    done
}

/// Core UI text for `lang` (the nearest language we have, `es-419` -> `es`), flattened; empty
/// when the language is unknown or its text is not loaded.
pub fn core_strings(lang: &str) -> HashMap<String, String> {
    let Some(lang) = plumblog_i18n::best_match(lang, &langs()) else {
        return HashMap::new();
    };
    let src = CORE_LOCALES
        .iter()
        .find(|(name, _)| *name == lang)
        .map(|(_, src)| *src)
        .or_else(|| loaded()?.core(lang));
    // Built by the build script or checked at load: a parse error here cannot happen.
    src.and_then(|s| plumblog_i18n::parse(s).ok())
        .unwrap_or_default()
}

impl ReaderLocales {
    /// # Errors
    /// What is wrong with the document, as a detail for the log.
    pub fn parse(json: &str) -> Result<Self, String> {
        let files = serde_json::from_str(json).map_err(|e| format!("reader.json: {e}"))?;
        Ok(Self { files })
    }

    /// The core JSON of `lang`.
    pub fn core(&self, lang: &str) -> Option<&str> {
        self.files.get(&format!("core/{lang}")).map(String::as_str)
    }

    /// Adds the files under `prefix` (`theme/`, `plugin/<name>/`) to `out`, named as the
    /// embedded tables name theirs.
    pub fn add_files(&'static self, prefix: &str, out: &mut Vec<(&'static str, &'static str)>) {
        for (key, text) in &self.files {
            if let Some(path) = key.strip_prefix(prefix) {
                out.push((path, text));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ReaderLocales, Settled, core_strings, locales_ready, set_test_langs, settle};
    use crate::theme_runtime::Fetched;

    const SAMPLE: &str = r#"{"core/ja":"{\"post\":{\"next\":\"\u6b21\u3078\"}}",
        "theme/locales/ja.toml.json":"{}","plugin/stats/locales/ja.toml.json":"{}"}"#;

    #[test]
    fn the_build_lists_every_locale_file() {
        let all = super::ALL_LANGS;
        for l in ["en", "es", "ja", "ko", "vi", "zh-hans", "zh-hant"] {
            assert!(all.contains(&l), "{l} in {all:?}");
        }
    }

    #[test]
    fn parses_the_assets_shape() {
        let r = ReaderLocales::parse(SAMPLE).unwrap();
        assert!(r.core("ja").unwrap().contains("\u{6b21}\u{3078}"));
        assert_eq!(r.core("ko"), None);
        let r: &'static ReaderLocales = Box::leak(Box::new(r));
        let (mut theme, mut stats, mut other) = (Vec::new(), Vec::new(), Vec::new());
        r.add_files("theme/", &mut theme);
        r.add_files("plugin/stats/", &mut stats);
        r.add_files("plugin/other/", &mut other);
        assert_eq!(theme, [("locales/ja.toml.json", "{}")]);
        assert_eq!(stats, [("locales/ja.toml.json", "{}")]);
        assert!(other.is_empty());
        assert!(ReaderLocales::parse("{}").unwrap().core("ja").is_none());
    }

    #[test]
    fn a_broken_document_is_an_error_not_a_panic() {
        for bad in ["", "[]", r#"{"ja":1}"#, r#"{"core/ja":{}}"#] {
            assert!(ReaderLocales::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn not_ready_while_a_language_lives_in_the_asset() {
        assert!(locales_ready(), "the repo's own languages are all embedded");
        set_test_langs(Some(&["en", "vi", "ja"]));
        assert!(!locales_ready());
        assert!(
            core_strings("ja").is_empty(),
            "no text before the asset loads"
        );
        assert!(!core_strings("vi").is_empty());
        set_test_langs(None);
    }

    #[test]
    fn missing_oversized_and_invalid_assets_are_final_but_network_failures_retry() {
        let is_final = |f| matches!(settle(f), Settled::Final(_));
        assert!(is_final(Fetched::Missing));
        assert!(is_final(Fetched::TooLarge(9)));
        assert!(is_final(Fetched::Body("nope".into())));
        assert!(
            is_final(Fetched::NotText),
            "the same bytes come back: never refetched"
        );
        assert!(matches!(
            settle(Fetched::Failed("HTTP 500".into())),
            Settled::Retry(_)
        ));
        assert!(matches!(
            settle(Fetched::Body("{}".into())),
            Settled::Loaded(_)
        ));
    }

    #[test]
    fn the_pre_render_waits_only_for_a_site_with_a_language_that_needs_the_asset() {
        let site = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        // The build has `ja` in the asset; it is not loaded (absent, or not yet).
        set_test_langs(Some(&["en", "vi", "ja"]));
        assert!(!locales_ready());
        assert!(
            !super::waits_for(&site(&["en", "vi"])),
            "an en/vi site runs"
        );
        assert!(!super::waits_for(&site(&["en"])));
        assert!(super::waits_for(&site(&["en", "ja"])), "a ja site waits");
        assert!(super::waits_for(&site(&["ja"])));
        // Loaded: nothing waits.
        assert!(!super::waits_for_in(true, &site(&["en", "ja"])));
        set_test_langs(None);
    }

    /// A fetch that stays pending until `gate` opens, then answers `answer`; counts its runs.
    fn gated(
        gate: &std::rc::Rc<std::cell::Cell<bool>>,
        runs: &std::rc::Rc<std::cell::Cell<u32>>,
        answer: bool,
    ) -> impl Future<Output = bool> {
        let (gate, runs) = (gate.clone(), runs.clone());
        async move {
            runs.set(runs.get() + 1);
            std::future::poll_fn(|_| {
                if gate.get() {
                    std::task::Poll::Ready(answer)
                } else {
                    std::task::Poll::Pending
                }
            })
            .await
        }
    }

    #[test]
    fn concurrent_cold_requests_share_one_fetch() {
        use std::task::{Context, Poll, Waker};
        let mut cx = Context::from_waker(Waker::noop());
        let gate = std::rc::Rc::new(std::cell::Cell::new(false));
        let runs = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut first = Box::pin(super::shared(gated(&gate, &runs, true)));
        let mut second = Box::pin(super::shared(gated(&gate, &runs, true)));
        assert!(first.as_mut().poll(&mut cx).is_pending());
        assert!(second.as_mut().poll(&mut cx).is_pending());
        gate.set(true);
        assert_eq!(first.as_mut().poll(&mut cx), Poll::Ready(true));
        assert_eq!(second.as_mut().poll(&mut cx), Poll::Ready(true));
        assert_eq!(runs.get(), 1, "one fetch, one subrequest");
        // Done: the next cold request (after a retryable failure, say) fetches again.
        let mut third = Box::pin(super::shared(gated(&gate, &runs, false)));
        assert_eq!(third.as_mut().poll(&mut cx), Poll::Ready(false));
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn a_waiter_never_hangs_when_the_fetching_request_goes_away() {
        use std::task::{Context, Poll, Waker};
        let mut cx = Context::from_waker(Waker::noop());
        let gate = std::rc::Rc::new(std::cell::Cell::new(false));
        let runs = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut lead = Box::pin(super::shared(gated(&gate, &runs, true)));
        let mut waiter = Box::pin(super::shared(gated(&gate, &runs, true)));
        assert!(lead.as_mut().poll(&mut cx).is_pending());
        assert!(waiter.as_mut().poll(&mut cx).is_pending());
        drop(lead); // the client left mid-fetch
        assert_eq!(
            waiter.as_mut().poll(&mut cx),
            Poll::Ready(false),
            "try again later"
        );
        assert_eq!(runs.get(), 1);
    }

    #[test]
    fn the_pre_render_says_why_it_waits() {
        set_test_langs(Some(&["en", "vi", "ja"]));
        let line = super::why_waiting(&["en".to_owned(), "ja".to_owned()]);
        assert!(line.contains("languages ja need"), "{line}");
        assert!(line.contains("/_i18n/reader.json"), "{line}");
        assert!(super::waiting_state(true, false, false).contains("could not be loaded"));
        assert!(super::waiting_state(false, false, false).contains("not loaded yet"));
        assert!(super::waiting_state(false, true, true).contains("rebuilding the pushed theme"));
        assert!(super::waiting_state(false, true, true).contains("next deploy"));
        assert!(super::waiting_state(false, true, false).contains("next request rebuilds"));
        set_test_langs(None);
    }
}
