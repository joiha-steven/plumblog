//! Tests of the theme choice (`super`), apart so the module stays under the file-length cap.

use super::{
    AtomicU8, Fetched, LogKind, decide, embedded, fallback, fallback_from, load, load_parsed,
    log_once_in, plain_name,
};
use crate::pages::source;
use plumblog_render::{PushedTheme, THEME_API};

const HASH: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

/// The embedded default, renamed `paper`, with `edit` applied to its files.
fn pushed(edit: impl Fn(&mut PushedTheme)) -> PushedTheme {
    let mut t = PushedTheme {
        kind: None,
        api: THEME_API,
        name: "paper".into(),
        version: "0.2.0".into(),
        hash: HASH.into(),
        files: source::THEME_FILES
            .iter()
            .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
            .collect(),
        assets: std::collections::BTreeMap::new(),
    };
    let manifest =
        t.files["theme.toml.json"].replacen("\"name\":\"spring\"", "\"name\":\"paper\"", 1);
    t.files.insert("theme.toml.json".into(), manifest);
    edit(&mut t);
    t
}

/// The default renamed `paper`, grown to about `total` bytes of `theme.json`: a third
/// each in CSS rules, template markup and locale keys, the three costs of a load.
pub(crate) fn padded(total: usize) -> String {
    use std::fmt::Write as _;
    let mut t = pushed(|_| {});
    let base = t.to_json().len();
    let third = total.saturating_sub(base) / 3;
    let mut css = t.files["style.css"].clone();
    let mut html = t.files["templates/tag.html"].clone();
    let mut locale: serde_json::Value =
        serde_json::from_str(&t.files["locales/en.toml.json"]).unwrap();
    let mut pad = serde_json::Map::new();
    let (c0, h0) = (css.len(), html.len());
    let mut pad_len = 0;
    let mut n = 0;
    while css.len() - c0 < third {
        let _ = writeln!(
            css,
            ".pad-{n} > a:hover {{ margin: 0 {n}px; color: var(--c-text); }}"
        );
        n += 1;
    }
    while html.len() - h0 < third {
        let _ = writeln!(
            html,
            "{{% if page.title %}}<p class=\"pad-{n}\">{{{{ page.title }}}}</p>{{% endif %}}"
        );
        n += 1;
    }
    while pad_len < third {
        let text = format!("Text number {n} for padding");
        pad_len += text.len() + 8;
        pad.insert(format!("k{n}"), text.into());
        n += 1;
    }
    locale["pad"] = pad.into();
    t.files.insert("style.css".into(), css);
    t.files.insert("templates/tag.html".into(), html);
    t.files
        .insert("locales/en.toml.json".into(), locale.to_string());
    t.to_json()
}

/// Cold load cost by `theme.json` size, natively (`cargo test --release -p
/// plumblog-worker -- --ignored --nocapture theme_load_cost`); wasm is 1.5-3x slower.
#[test]
#[ignore = "timing table, run by hand"]
fn theme_load_cost() {
    for kb in [77, 256, 512, 1024, 2048] {
        let json = padded(kb * 1024);
        let mut best = f64::MAX;
        for _ in 0..5 {
            let t0 = std::time::Instant::now();
            load("paper", &json).unwrap();
            best = best.min(t0.elapsed().as_secs_f64() * 1000.0);
        }
        println!(
            "theme.json {:>5} KB: parse+load {best:.1} ms",
            json.len() / 1024
        );
    }
}

#[test]
fn a_valid_push_loads_with_its_own_assets_and_cache_tag() {
    let p = load_parsed("paper", pushed(|_| {})).unwrap();
    assert_eq!(p.theme.name(), "paper");
    assert_eq!(p.tag, "-ta1b2c3d4e5f60718");
    assert!(
        p.theme.css().contains("/_theme/paper/assets/fonts/"),
        "fonts from the push"
    );
}

#[test]
fn missing_templates_come_from_the_default() {
    let t = pushed(|t| {
        t.files
            .retain(|p, _| !p.starts_with("templates/") || p == "templates/base.html");
    });
    assert!(load_parsed("paper", t.clone()).is_ok());
}

#[test]
fn every_failure_falls_back_to_the_default() {
    type Edit = fn(&mut PushedTheme);
    let edits: [(Edit, &str); 3] = [
        (
            |t| {
                t.files.remove("theme.toml.json");
            },
            r#"file.missing path="theme.toml.json""#,
        ),
        (
            |t| {
                t.files
                    .insert("templates/home.html".into(), "{% if %}".into());
            },
            "home.html",
        ),
        (
            |t| {
                let s =
                    t.files["theme.toml.json"].replace("\"name\":\"paper\"", "\"name\":\"other\"");
                t.files.insert("theme.toml.json".into(), s);
            },
            "not the active theme",
        ),
    ];
    for (edit, why) in edits {
        let e = load_parsed("paper", pushed(edit)).err().expect(why);
        assert!(e.contains(why), "{why}: {e}");
    }
    // Another api either way: the first format (TOML text in `files`) is not read.
    let other_api = |api: u32| {
        format!(r#"{{"api":{api},"name":"paper","version":"1","hash":"{HASH}","files":{{}}}}"#)
    };
    let (newer, older) = (
        other_api(plumblog_render::THEME_API_POOL + 1),
        other_api(THEME_API - 1),
    );
    for (json, why) in [
        ("{not json", "theme.json"),
        (newer.as_str(), "api"),
        (older.as_str(), "api"),
    ] {
        let e = load("paper", json).err().expect(why);
        assert!(e.contains(why), "{why}: {e}");
        assert!(
            matches!(decide("paper", Fetched::Body(json.to_owned())), Ok(None)),
            "{why}"
        );
    }
    assert!(matches!(decide("paper", Fetched::Missing), Ok(None)));
    // A failed fetch is retried later: it decides nothing for the isolate.
    assert!(decide("paper", Fetched::Failed("x".into())).is_err());
    assert!(embedded().is_ok());
}

#[test]
fn a_render_failure_falls_back_only_from_a_pushed_theme() {
    // No pushed theme in this isolate: a failing default has nothing behind it.
    assert!(fallback("/x", "boom").is_none());
    let t = fallback_from("paper", "/x", "boom").expect("the default");
    assert_eq!(t.name(), "spring");
}

#[test]
fn a_document_over_the_cap_is_never_parsed() {
    assert!(matches!(
        decide("paper", Fetched::TooLarge(super::MAX_DOCUMENT + 1)),
        Ok(None)
    ));
}

#[test]
fn each_log_kind_is_logged_once_without_hiding_the_others() {
    let logged = AtomicU8::new(0);
    let once = |k| log_once_in(&logged, k, "theme.pushed_test");
    assert!(once(LogKind::FetchFailed));
    assert!(!once(LogKind::FetchFailed));
    // A later render failure still logs, once.
    assert!(once(LogKind::RenderFailed));
    assert!(!once(LogKind::RenderFailed));
    for k in [
        LogKind::Missing,
        LogKind::Invalid,
        LogKind::TooLarge,
        LogKind::PackageFetchFailed,
    ] {
        assert!(once(k));
    }
}

#[test]
fn theme_names_are_plain_path_segments() {
    for ok in ["paper", "a-b_1"] {
        assert!(plain_name(ok), "{ok}");
    }
    for bad in ["", "../x", "a/b", "Paper", "1a", &"a".repeat(65)] {
        assert!(!plain_name(bad), "{bad}");
    }
}

#[test]
fn a_pushed_theme_loads_whatever_happened_to_the_reader_asset() {
    use std::task::{Context, Poll, Waker};
    // Every future here is ready at once: one poll finishes it.
    fn run<F: Future>(f: F) -> F::Output {
        match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("pending"),
        }
    }
    let body = pushed(|_| {}).to_json();
    // The asset step failed (network, or final: missing, oversized, invalid): `false`.
    let loaded = run(super::steps("paper", async { false }, async {
        Fetched::Body(body.clone())
    }));
    assert_eq!(
        loaded.unwrap().expect("the pushed theme").theme.name(),
        "paper"
    );
    // Same with the asset in; and a missing theme is still the default.
    let ok = run(super::steps("paper", async { true }, async {
        Fetched::Body(body)
    }));
    assert!(ok.unwrap().is_some());
    let none = run(super::steps("paper", async { false }, async {
        Fetched::Missing
    }));
    assert!(none.unwrap().is_none());
}

/// Polls `f` once: every future here is ready at once.
fn now<F: Future>(f: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("pending"),
    }
}

#[test]
fn a_pushed_theme_built_before_the_reader_asset_is_not_cached_in_its_languages_until_rebuilt() {
    use crate::reader_locales::{ReaderLocales, locales_ready, set_test_langs, set_test_loaded};
    // Any key the default theme lacks in ja: the asset below gives it.
    let key = crate::keys::PAGE_FAILED;
    set_test_langs(Some(&["en", "vi", "ja"]));
    // A cold isolate: the asset fetch failed and may be retried, so it is not in.
    let body = pushed(|_| {}).to_json();
    let p = now(super::steps("paper", async { false }, async {
        Fetched::Body(body)
    }))
    .unwrap()
    .expect("the pushed theme");
    assert!(!super::ready_with(&p, locales_ready()));
    assert!(super::rebuilt(&p).is_none(), "nothing to rebuild with yet");
    // The next request's fetch succeeds.
    let asset = r#"{"theme/locales/ja.toml.json":"{\"error\":{\"page_failed\":\"JA\"}}"}"#;
    let asset: &'static ReaderLocales = Box::leak(Box::new(ReaderLocales::parse(asset).unwrap()));
    set_test_loaded(Some(asset));
    assert!(locales_ready());
    assert!(
        !super::ready_with(&p, locales_ready()),
        "the theme built without the asset lacks its ja text: its ja pages must not be cached"
    );
    assert_ne!(p.theme.text("ja", key, &[]), "JA");
    // Rebuilt from the kept push, now with the asset: complete, same cache tag.
    let full = super::rebuilt(&p).expect("a rebuild").unwrap();
    assert!(super::ready_with(&full, locales_ready()));
    assert_eq!(full.theme.text("ja", key, &[]), "JA");
    assert_eq!(full.tag, p.tag);
    assert!(
        super::rebuilt(&full).is_none(),
        "complete: nothing more to rebuild"
    );
    set_test_loaded(None);
    set_test_langs(None);
}

#[test]
fn a_theme_json_that_is_not_utf8_is_final() {
    assert!(matches!(decide("paper", Fetched::NotText), Ok(None)));
}

#[test]
fn prepare_rebuilds_the_pushed_theme_once_the_reader_asset_comes_in() {
    use crate::reader_locales::{ReaderLocales, locales_ready, set_test_langs, set_test_loaded};
    let key = crate::keys::PAGE_FAILED;
    set_test_langs(Some(&["en", "vi", "ja"]));
    let slots: &'static super::Slots = Box::leak(Box::new(super::Slots::new()));
    // The first request: the asset fetch failed (retryable), the push loaded without it.
    let body = pushed(|_| {}).to_json();
    let choice = now(super::steps("paper", async { false }, async {
        Fetched::Body(body)
    }))
    .unwrap();
    slots.settle(choice);
    let p = slots.active().expect("the pushed theme");
    assert!(!super::ready_with(p, locales_ready()));
    // A later request: `prepare` runs the asset step, which succeeds this time.
    let asset = r#"{"theme/locales/ja.toml.json":"{\"error\":{\"page_failed\":\"JA\"}}"}"#;
    let asset: &'static ReaderLocales = Box::leak(Box::new(ReaderLocales::parse(asset).unwrap()));
    now(slots.after_asset(async {
        set_test_loaded(Some(asset));
        true
    }));
    let p = slots.active().expect("the pushed theme");
    assert!(
        super::ready_with(p, locales_ready()),
        "after the asset came in, the request renders with the rebuilt theme"
    );
    assert_eq!(p.theme.text("ja", key, &[]), "JA");
    set_test_loaded(None);
    set_test_langs(None);
}
