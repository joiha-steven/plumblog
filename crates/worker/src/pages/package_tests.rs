//! Pages rendered with plugins installed into R2 (`crate::theme_package` slot).

use super::db::Db;
use super::sample::SampleSource;
use super::tests_support::run;
use super::{Outcome, render_in};
use crate::plugin_package::fixture::{Fake, doc, value};
use crate::theme_package::{select_with, selected};
use plumblog_store::memory::MemoryStore;
use plumblog_store::{PluginState, SettingsStore};

/// The home page as the current choice renders it over `db`: (body, cacheable).
fn home(db: &MemoryStore) -> (String, bool) {
    let choice = crate::theme_runtime::choose("");
    match run(render_in(
        &choice,
        SampleSource::get(),
        &Db(db),
        &Db(db),
        "/",
        "",
    ))
    .unwrap()
    {
        Outcome::Page {
            status,
            body,
            cacheable,
            ..
        } => {
            assert_eq!(status, 200);
            (body, cacheable)
        }
        _ => panic!("home is a page"),
    }
}

fn enable(db: &MemoryStore, name: &str) {
    run(db.put_plugin(PluginState {
        id: name.into(),
        enabled: true,
        disabled_reason: None,
        updated_at: 1,
    }))
    .unwrap();
}

#[test]
fn an_enabled_installed_plugin_renders_its_partial_and_a_broken_one_is_left_out() {
    let mut fake = Fake::default();
    let (good, broken) = (value("hello", 1), value("badapi", 2));
    fake.put(&good, doc("hello", 1, ""));
    fake.put(&broken, doc("badapi", 2, r#","api":{"min":999,"max":999}"#));
    let db = MemoryStore::default();
    enable(&db, "hello");
    enable(&db, "badapi");
    // Nothing installed: the default, and the stored switch names no plugin it has.
    run(select_with(None, None, &fake.fetch()));
    let (plain, cacheable) = home(&db);
    assert!(cacheable && !plain.contains("pkg-hello"));

    let both = format!("{broken},{good}");
    run(select_with(None, Some(&both), &fake.fetch()));
    let (body, cacheable) = home(&db);
    assert!(
        body.contains(r#"<p class="pkg-hello">from hello</p>"#),
        "{body}"
    );
    assert!(!body.contains("pkg-badapi"));
    assert!(cacheable, "a settled set caches like the default");

    // Switched off: the partial is gone, the page still renders.
    run(db.put_plugin(PluginState {
        id: "hello".into(),
        enabled: false,
        disabled_reason: None,
        updated_at: 2,
    }))
    .unwrap();
    assert!(!home(&db).0.contains("pkg-hello"));
    run(select_with(None, None, &fake.fetch()));
    assert!(selected().is_none());
}

#[test]
fn a_page_built_while_a_plugin_read_failed_is_never_cacheable() {
    let mut fake = Fake::default();
    let v = value("hello", 1);
    fake.put(&v, doc("hello", 1, ""));
    let key = plumblog_model::package_store::PackageRef::parse(
        plumblog_model::package_store::PackageKind::Plugin,
        &v,
    )
    .unwrap()
    .doc_key();
    fake.failing.borrow_mut().insert(key.clone());
    let db = MemoryStore::default();
    enable(&db, "hello");
    run(select_with(None, Some(&v), &fake.fetch()));
    let (body, cacheable) = home(&db);
    assert!(!body.contains("pkg-hello"));
    assert!(!cacheable, "same key as the full set: must not be cached");
    fake.failing.borrow_mut().remove(&key);
    run(select_with(None, Some(&v), &fake.fetch()));
    let (body, cacheable) = home(&db);
    assert!(body.contains("pkg-hello") && cacheable);
    run(select_with(None, None, &fake.fetch()));
}
