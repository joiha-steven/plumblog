//! Languages whose reader text is the static asset (`reader_locales`): before it loads their
//! pages are not cacheable, after it the theme speaks them.

use super::db::Db;
use super::sample::SampleSource;
use super::tests::run;
use super::{Outcome, render, render_in};
use crate::reader_locales::{ReaderLocales, locales_ready, set_test_langs};
use plumblog_store::memory::MemoryStore;

fn home_cacheable() -> bool {
    let store = Db(&MemoryStore::default());
    match run(render(SampleSource::get(), &store, &store, "/", "")).unwrap() {
        Outcome::Page { cacheable, .. } => cacheable,
        _ => panic!("home is a page"),
    }
}

#[test]
fn a_page_is_not_cacheable_until_the_reader_asset_loaded() {
    assert!(
        locales_ready() && home_cacheable(),
        "only embedded languages: cacheable as before"
    );
    set_test_langs(Some(&["en", "vi", "ja"]));
    assert!(!locales_ready());
    assert!(
        !home_cacheable(),
        "a language lives in the asset and it is not loaded"
    );
    set_test_langs(None);
    assert!(home_cacheable());
}

/// One theme file and one plugin file of `ja`, as the asset carries them.
const ASSET: &str = r#"{
  "core/ja":"{\"page\":{\"not_found\":\"JA not found\"}}",
  "theme/locales/ja.toml.json":"{\"meta\":{\"description\":\"JA theme text\"}}",
  "plugin/stats/locales/ja.toml.json":"{\"meta\":{\"description\":\"JA plugin text\"}}"}"#;

#[test]
fn the_theme_speaks_the_asset_languages_once_it_is_fed_to_the_loader() {
    let extra: &'static ReaderLocales = Box::leak(Box::new(ReaderLocales::parse(ASSET).unwrap()));
    let base = crate::theme_runtime::build(None).unwrap();
    let full = crate::theme_runtime::build(Some(extra)).unwrap();
    let en = base.description("en");
    assert_eq!(base.description("ja"), en, "before the asset: English");
    assert_eq!(full.description("ja").as_deref(), Some("JA theme text"));
    assert_eq!(
        full.description("en"),
        en,
        "embedded languages are unchanged"
    );
    // The pushed theme's fallback files carry the extra language too.
    let files = crate::theme_runtime::default_files(Some(extra));
    assert!(files.iter().any(|(p, _)| *p == "locales/ja.toml.json"));
    assert!(
        !crate::theme_runtime::default_files(None)
            .iter()
            .any(|(p, _)| *p == "locales/ja.toml.json")
    );
}

#[test]
fn a_page_rendered_with_the_early_choice_stays_uncached_after_the_asset_loads() {
    // Request A chooses its theme while the asset is not in...
    set_test_langs(Some(&["en", "vi", "ja"]));
    let choice = crate::theme_runtime::choose();
    assert!(!choice.ready);
    // ...request B loads it while A awaits storage (the global now says ready)...
    set_test_langs(None);
    assert!(locales_ready());
    // ...A's page, built from the base theme, must not become cacheable.
    let store = Db(&MemoryStore::default());
    let out = run(render_in(
        &choice,
        SampleSource::get(),
        &store,
        &store,
        "/",
        "",
    ))
    .unwrap();
    match out {
        Outcome::Page { cacheable, .. } => assert!(!cacheable),
        _ => panic!("home is a page"),
    }
}
