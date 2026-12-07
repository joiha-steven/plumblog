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

/// Set when the asset is not in the deployment (404): final for the isolate, never fetched
/// again. Pages in the other languages then stay English and uncached, and the log says so.
static ABSENT: AtomicBool = AtomicBool::new(false);

/// Whether a fetch of the asset is still worth making (a pre-render run budgets for it).
pub fn fetch_pending() -> bool {
    !locales_ready() && !ABSENT.load(Ordering::Relaxed)
}

/// What a fetch of the asset settled.
enum Settled {
    Loaded(ReaderLocales),
    /// 404: the deployment lacks it; asking again cannot help.
    Absent,
    /// Anything else may pass: ask again on a later request.
    Retry(String),
}

fn settle(fetched: Fetched) -> Settled {
    match fetched {
        Fetched::Body(body) => match ReaderLocales::parse(&body) {
            Ok(r) => Settled::Loaded(r),
            Err(e) => Settled::Retry(e),
        },
        Fetched::Missing => Settled::Absent,
        Fetched::TooLarge(n) => {
            Settled::Retry(format!("{ASSET_PATH} is {n} bytes, over the limit"))
        }
        Fetched::Failed(e) => Settled::Retry(e),
    }
}

/// Fetches the asset once per isolate. True when there is nothing more to wait for: the asset
/// is in ([`locales_ready`]) or the deployment lacks it (404, final, logged once, never fetched
/// again). Another failure is logged once per isolate and leaves nothing set: false, the
/// request in hand renders English-only and the next one tries again.
pub async fn load(env: &Env) -> bool {
    if locales_ready() || ABSENT.load(Ordering::Relaxed) {
        return true;
    }
    let (problem, done) = match settle(fetch_asset(env, ASSET_PATH).await) {
        Settled::Loaded(r) => {
            // Two requests may race through the await; the first copy stands.
            let _ = LOADED.set(r);
            return true;
        }
        Settled::Absent => {
            ABSENT.store(true, Ordering::Relaxed);
            (format!("{ASSET_PATH} is not in the assets"), true)
        }
        Settled::Retry(e) => (e, false),
    };
    log_once(
        LogKind::ReaderLocales,
        &format!(
            "i18n.reader_locales_failed detail={problem}; other languages' pages are English \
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
    fn a_404_is_final_and_other_failures_are_retried() {
        assert!(matches!(settle(Fetched::Missing), Settled::Absent));
        assert!(matches!(
            settle(Fetched::Failed("HTTP 500".into())),
            Settled::Retry(_)
        ));
        assert!(matches!(settle(Fetched::TooLarge(9)), Settled::Retry(_)));
        assert!(matches!(
            settle(Fetched::Body("nope".into())),
            Settled::Retry(_)
        ));
        assert!(matches!(
            settle(Fetched::Body("{}".into())),
            Settled::Loaded(_)
        ));
    }
}
