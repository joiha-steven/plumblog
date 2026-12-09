use super::*;
use crate::pages::source;
use crate::plugin_package::fixture::{Fake, doc as plugin_doc, value};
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

fn load(r: &ThemeRef, json: &str) -> Result<Loaded, String> {
    load_parsed(r, &parse(r, json)?, Vec::new())
}

fn slot_pair() -> Option<Pair> {
    SLOT.with(|s| s.borrow().as_ref().map(|(p, _)| p.clone()))
}

fn reset() {
    SLOT.with(|s| *s.borrow_mut() = None);
    LOGGED.with(|l| *l.borrow_mut() = None);
}

fn names() -> Vec<String> {
    let l = selected().expect("a set loaded");
    l.theme
        .plugin_names()
        .iter()
        .map(|n| (*n).to_owned())
        .collect()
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
    let other = ThemeRef::parse(PackageKind::Theme, "steven/paper@1.0.0#0000000000000000").unwrap();
    assert!(load(&other, &doc()).err().unwrap().contains("hash"));
    let renamed = ThemeRef::parse(PackageKind::Theme, "steven/ink@1.0.0#a1b2c3d4e5f60718").unwrap();
    assert!(load(&renamed, &doc()).is_err());
}

#[test]
fn a_malformed_value_is_refused_without_a_read_and_settled() {
    reset();
    futures_lite_block(select(Some("not a reference"), None));
    assert!(selected().is_none());
    assert_eq!(slot_pair(), Some((Some("not a reference".into()), None)));
    // No value: nothing selected, nothing kept.
    futures_lite_block(select(None, None));
    assert!(SLOT.with(|s| s.borrow().is_none()));
}

#[test]
fn a_failed_reload_of_a_stale_theme_keeps_it() {
    use crate::reader_locales::{ReaderLocales, set_test_langs, set_test_loaded};
    const VALUE: &str = "steven/paper@1.0.0#a1b2c3d4e5f60718";
    reset();
    set_test_langs(Some(&["en", "vi", "ja"]));
    // Loaded while the reader asset was not in: partial.
    let l = load(&ThemeRef::parse(PackageKind::Theme, VALUE).unwrap(), &doc()).unwrap();
    assert!(l.partial);
    let pair = (Some(VALUE.to_owned()), None);
    SLOT.with(|s| *s.borrow_mut() = Some((pair, Some(Rc::new(l)))));
    // The asset came in, so the copy is stale; the reload's read fails (no R2 natively,
    // as a transient error would in a Worker).
    let asset: &'static ReaderLocales = Box::leak(Box::new(ReaderLocales::parse("{}").unwrap()));
    set_test_loaded(Some(asset));
    futures_lite_block(select(Some(VALUE), None));
    let kept = selected().expect("the partial theme still renders, not the default");
    assert!(kept.partial, "and its pages stay uncached");
    // A different value that fails to read renders the default, as before.
    futures_lite_block(select(Some("steven/ink@1.0.0#a1b2c3d4e5f60718"), None));
    assert!(selected().is_none());
    set_test_loaded(None);
    set_test_langs(None);
    reset();
}

#[test]
fn null_null_is_the_default_with_no_read_and_no_slot() {
    reset();
    let fake = Fake::default();
    futures_lite_block(select_with(None, None, &fake.fetch()));
    assert_eq!(fake.reads.get(), 0);
    assert!(SLOT.with(|s| s.borrow().is_none()));
    assert!(selected().is_none() && !incomplete());
    let c = theme_runtime::choose("");
    assert_eq!((c.tag, c.complete), ("", true));
    let embedded = theme_runtime::embedded().unwrap();
    assert!(
        std::ptr::eq(std::ptr::from_ref(&*c.theme.unwrap()), embedded),
        "the embedded default itself, not a rebuilt copy"
    );
}

#[test]
fn an_installed_plugin_loads_beside_the_bundled_ones_once_per_value() {
    reset();
    let mut fake = Fake::default();
    let v = value("hello", 1);
    fake.put(&v, plugin_doc("hello", 1, ""));
    futures_lite_block(select_with(None, Some(&v), &fake.fetch()));
    assert_eq!(fake.reads.get(), 1);
    let l = selected().expect("the default theme with the plugin");
    assert!(!l.installed && !l.incomplete);
    assert_eq!(
        l.tag, "",
        "no tag of its own: content_version covers the set"
    );
    let names = names();
    assert!(names.contains(&"hello".to_owned()), "{names:?}");
    for (bundled, _) in source::PLUGIN_FILES {
        assert!(names.contains(&(*bundled).to_owned()), "{bundled} kept");
    }
    // The Plugins API lists and toggles what `current` holds: the installed one is there.
    let current = theme_runtime::current().unwrap();
    assert!(current.plugin_names().contains(&"hello"));
    assert!(current.plugin_meta("en").iter().any(|m| m.name == "hello"));
    // Same value: one compare, no read, the same theme.
    futures_lite_block(select_with(None, Some(&v), &fake.fetch()));
    assert_eq!(fake.reads.get(), 1);
    assert!(Rc::ptr_eq(&l, &selected().unwrap()));
    // Back to NULL: the slot empties and the default renders as before.
    futures_lite_block(select_with(None, None, &fake.fetch()));
    assert!(selected().is_none());
    reset();
}

#[test]
fn a_broken_plugin_is_skipped_and_the_good_one_beside_it_loads() {
    reset();
    let mut fake = Fake::default();
    let bundled = source::PLUGIN_FILES[0].0;
    let wrong_hash = value("drift", 7);
    let cases = [
        ("badapi", 2, r#","api":{"min":999,"max":999}"#),
        ("needs", 3, r#","requires":["STATS"]"#),
        (bundled, 4, ""),
        ("good", 5, ""),
    ];
    let mut refs = Vec::new();
    for (name, n, extra) in cases {
        let v = value(name, n);
        fake.put(&v, plugin_doc(name, n, extra));
        refs.push(v);
    }
    // Stored under the reference, but the document's hash is another one.
    fake.put(&wrong_hash, plugin_doc("drift", 8, ""));
    refs.push(wrong_hash);
    // Missing from R2, a second plugin named `good`, and a malformed reference.
    refs.push(value("gone", 9));
    refs.push("other/good@1.0.0#0505050505050505".to_owned());
    refs.push("not a ref".to_owned());
    let all = refs.join(",");
    futures_lite_block(select_with(None, Some(&all), &fake.fetch()));
    // One read per well-formed reference, none for the malformed one or the repeated name.
    assert_eq!(fake.reads.get(), 6);
    let l = selected().expect("the good one loaded");
    assert!(!l.incomplete, "refusals are settled, not retried");
    let names = names();
    assert!(names.contains(&"good".to_owned()));
    for skipped in ["badapi", "needs", "drift", "gone"] {
        assert!(
            !names.contains(&skipped.to_owned()),
            "{skipped} in {names:?}"
        );
    }
    assert_eq!(
        names.iter().filter(|n| *n == bundled).count(),
        1,
        "bundled kept once"
    );
    futures_lite_block(select_with(None, Some(&all), &fake.fetch()));
    assert_eq!(fake.reads.get(), 6, "settled: no reload");
    reset();
}

#[test]
fn a_malformed_plugin_value_settles_without_reads() {
    reset();
    let fake = Fake::default();
    futures_lite_block(select_with(None, Some("garbage,,x@y"), &fake.fetch()));
    assert_eq!(fake.reads.get(), 0);
    assert!(
        selected().is_none(),
        "nothing installed is left: today's path exactly"
    );
    assert_eq!(slot_pair(), Some((None, Some("garbage,,x@y".into()))));
    futures_lite_block(select_with(None, Some("garbage,,x@y"), &fake.fetch()));
    assert_eq!(fake.reads.get(), 0);
    reset();
}

#[test]
fn at_most_sixteen_plugins_are_read() {
    reset();
    let mut fake = Fake::default();
    let refs: Vec<String> = (0..17u8)
        .map(|i| {
            let name = format!("p{i}");
            let v = value(&name, i + 10);
            fake.put(&v, plugin_doc(&name, i + 10, ""));
            v
        })
        .collect();
    futures_lite_block(select_with(None, Some(&refs.join(",")), &fake.fetch()));
    assert_eq!(fake.reads.get(), 16);
    let names = names();
    assert!(names.contains(&"p15".to_owned()) && !names.contains(&"p16".to_owned()));
    reset();
}

#[test]
fn a_failed_plugin_read_leaves_the_set_incomplete_until_it_loads() {
    reset();
    let mut fake = Fake::default();
    let (a, b) = (value("one", 1), value("two", 2));
    fake.put(&a, plugin_doc("one", 1, ""));
    fake.put(&b, plugin_doc("two", 2, ""));
    let key = PackageRef::parse(PackageKind::Plugin, &b)
        .unwrap()
        .doc_key();
    fake.failing.borrow_mut().insert(key.clone());
    let both = format!("{a},{b}");
    futures_lite_block(select_with(None, Some(&both), &fake.fetch()));
    assert!(incomplete());
    let c = theme_runtime::choose("");
    assert!(!c.complete, "pages built without `two` are never cached");
    assert_eq!(
        c.tag, "",
        "the full set's key, so it must not be cached under it"
    );
    assert!(!names().contains(&"two".to_owned()));
    // The next request reads again; once R2 answers, the set is whole and settles.
    fake.failing.borrow_mut().remove(&key);
    futures_lite_block(select_with(None, Some(&both), &fake.fetch()));
    assert_eq!(fake.reads.get(), 4);
    assert!(!incomplete() && theme_runtime::choose("").complete);
    assert!(names().contains(&"two".to_owned()));
    futures_lite_block(select_with(None, Some(&both), &fake.fetch()));
    assert_eq!(fake.reads.get(), 4, "settled");
    reset();
}

/// A set of `names`, each a good plugin that passes every check alone.
fn set_of(names: &[&str]) -> Set {
    let mut fake = Fake::default();
    let refs: Vec<String> = names
        .iter()
        .zip(1u8..)
        .map(|(name, n)| {
            let v = value(name, n);
            fake.put(&v, plugin_doc(name, n, ""));
            v
        })
        .collect();
    futures_lite_block(plugin_package::read(
        Some(&refs.join(",")),
        &fake.fetch(),
        true,
    ))
}

/// The default theme with `p`, as `build` makes it when no installed theme renders.
fn default_with(p: Vec<Plugin>) -> Result<Loaded, String> {
    let (theme, partial, tag) = theme_runtime::with_plugins(p)?;
    Ok(Loaded {
        theme,
        tag,
        partial,
        installed: false,
        incomplete: false,
    })
}

fn has(p: &[Plugin], name: &str) -> bool {
    p.iter().any(|x| x.name() == name)
}

#[test]
fn a_combined_build_failure_drops_only_the_plugins_that_cause_it() {
    reset();
    let set = set_of(&["alpha", "beta", "gamma"]);
    let calls = std::cell::Cell::new(0);
    let names_of = |l: &Loaded| -> Vec<String> {
        l.theme
            .plugin_names()
            .iter()
            .map(|n| (*n).to_owned())
            .collect()
    };
    // Each builds alone; alpha and beta together do not: beta (the later one) goes.
    let l = with_or_without(&set, false, |p| {
        calls.set(calls.get() + 1);
        if has(&p, "alpha") && has(&p, "beta") {
            return Err("alpha and beta together".into());
        }
        default_with(p)
    })
    .expect("a theme");
    let n = names_of(&l);
    assert!(
        n.contains(&"alpha".into()) && n.contains(&"gamma".into()),
        "{n:?}"
    );
    assert!(!n.contains(&"beta".into()), "{n:?}");
    assert!(
        calls.get() <= 3 + 2,
        "bounded by the set: {} builds",
        calls.get()
    );
    // One plugin breaks any build it is in: only it goes, the good ones after it stay.
    let l = with_or_without(&set, false, |p| {
        if has(&p, "alpha") {
            return Err("alpha breaks it".into());
        }
        default_with(p)
    })
    .expect("a theme");
    let n = names_of(&l);
    assert!(
        n.contains(&"beta".into()) && n.contains(&"gamma".into()),
        "{n:?}"
    );
    assert!(!n.contains(&"alpha".into()), "{n:?}");
    // The base itself fails: no plugin is blamed, the error is the base's.
    let e = with_or_without(&set, false, |_| Err::<Loaded, _>("base".to_owned()));
    assert_eq!(e.err().as_deref(), Some("base"));
    reset();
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
