//! Reader text of the languages the wasm does not embed (`locales_embed::EMBEDDED_LANGS`): one
//! static asset, `/_i18n/reader.json` (scripts/assemble-assets), fetched once per isolate by
//! [`load`]. Until it is in, pages in those languages are not cacheable ([`locales_ready`]) and
//! render with English text, so a failed fetch costs a slow, plain page, never a wrong cached one.

use crate::pages::source::{ALL_LANGS, CORE_LOCALES, EMBEDDED_LANGS};
use crate::theme_runtime::{Fetched, LogKind, fetch_asset, log_once};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Whether pages in any of `languages` cannot be cached yet: the asset is not in and one of
/// them is not embedded.
pub fn waits_for(languages: &[String]) -> bool {
    waits_for_in(locales_ready(), languages)
}

fn waits_for_in(ready: bool, languages: &[String]) -> bool {
    !ready && !languages.iter().all(|l| embedded_lang(l))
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
    LOADED.get()
}

/// True when every language's text is at hand: the asset is in, or nothing lives in it.
/// A page built while this is false lacks some language's text and must not be cached.
pub fn locales_ready() -> bool {
    LOADED.get().is_some() || !needs_asset()
}

/// Set when the asset cannot be had in this isolate (missing, too large, invalid): final,
/// never fetched again. Pages in the languages beyond the embedded ones then stay English and
/// uncached, and the log says so.
static GAVE_UP: AtomicBool = AtomicBool::new(false);

/// Whether a fetch of the asset is still worth making (a pre-render run budgets for it).
pub fn fetch_pending() -> bool {
    !locales_ready() && !GAVE_UP.load(Ordering::Relaxed)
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
        Fetched::Failed(e) => Settled::Retry(e),
    }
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
        .or_else(|| LOADED.get()?.core(lang));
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
}
