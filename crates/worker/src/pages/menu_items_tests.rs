//! The main menu's items (`site_menu`: tags, pages, links) and its fallback to the deprecated
//! `site_menu_tags`, over the in-memory store. tools/worker-test/menu-tags.test.mjs runs the
//! write rules on D1.

use super::seed;
use super::taxon_tests::{Add, T0, add, get, post};
use super::tests_support::run;
use plumblog_model::TagId;
use plumblog_store::memory::MemoryStore;
use plumblog_store::{
    NewUser, PostKind, PostStatus, PostStore, SettingsStore, TaxonomyStore, UserStore,
};

pub(super) fn site() -> MemoryStore {
    let db = MemoryStore::default();
    run(seed::sample_settings(&db)).unwrap();
    run(db.create_user(NewUser {
        login: "author".into(),
        slug: "author".into(),
        display_name: "Author".into(),
        bio: String::new(),
        role: plumblog_model::Role::Owner,
        password_hash: None,
        created_at: 0,
    }))
    .unwrap();
    db
}

pub(super) fn tag(db: &MemoryStore, slug: &str, name: &str) -> TagId {
    run(db.ensure_tag(slug, name)).unwrap()
}

pub(super) fn page(slug: &str, title: &str) -> Add {
    Add {
        kind: PostKind::Page,
        title: Some(title.to_owned()),
        ..post("en", slug, T0)
    }
}

pub(super) fn set(db: &MemoryStore, key: &str, value: &str) {
    run(db.put_setting(key, value, 9)).unwrap();
}

/// Every link of the header menu's site nav as written: `<a href=...>` up to its label.
fn links(html: &str) -> Vec<String> {
    let Some(nav) = html.split("<nav class=\"site-nav\"").nth(1) else {
        return Vec::new();
    };
    nav.split("</nav>")
        .next()
        .unwrap()
        .split("<a ")
        .skip(1)
        .map(|a| a.split_once("</a>").unwrap().0.to_owned())
        .collect()
}

#[test]
fn tags_pages_and_links_mix_in_the_owners_order() {
    let db = site();
    let travel = tag(&db, "travel", "Travel");
    add(
        &db,
        Add {
            tags: vec![travel],
            ..post("en", "trip", T0)
        },
    );
    let about = add(&db, page("about", "About me"));
    set(
        &db,
        "site_menu",
        &format!(
            r#"[{{"page":{}}},{{"tag":{}}},{{"label":"GitHub","url":"https://github.com/x"}},{{"label":"Home","url":"https://blog.test/"}}]"#,
            about.0, travel.0
        ),
    );
    assert_eq!(
        links(&get(&db, "/").1),
        [
            r#"href="/about">About me"#,
            r#"href="/tag/travel">Travel"#,
            r#"href="https://github.com/x" rel="noopener">GitHub"#,
            r#"href="https://blog.test/">Home"#,
        ]
    );
    // On its own page the page's item is current.
    let (status, about_page) = get(&db, "/about");
    assert_eq!(status, 200);
    assert_eq!(
        links(&about_page)[0],
        r#"href="/about" aria-current="page">About me"#
    );
}

/// No `site_menu` row: the old tag list still shows; once `site_menu` is set it alone counts,
/// even as `[]`.
#[test]
fn site_menu_tags_is_read_until_site_menu_is_set() {
    let db = site();
    let a = tag(&db, "a", "Alpha");
    add(
        &db,
        Add {
            tags: vec![a],
            ..post("en", "e1", T0)
        },
    );
    set(&db, "site_menu_tags", &format!("[{}]", a.0));
    assert_eq!(links(&get(&db, "/").1), [r#"href="/tag/a">Alpha"#]);
    set(&db, "site_menu", r#"[{"label":"Now","url":"/now"}]"#);
    assert_eq!(links(&get(&db, "/").1), [r#"href="/now">Now"#]);
    set(&db, "site_menu", "[]");
    assert!(links(&get(&db, "/").1).is_empty());
}

/// A bad stored value (written around the API) is logged and shows no menu, never a script
/// link and never the old tags instead.
#[test]
fn a_bad_site_menu_is_logged_and_shows_nothing() {
    let db = site();
    let a = tag(&db, "a", "Alpha");
    add(
        &db,
        Add {
            tags: vec![a],
            ..post("en", "e1", T0)
        },
    );
    set(&db, "site_menu_tags", &format!("[{}]", a.0));
    for bad in [
        r#"[{"label":"x","url":"javascript:alert(1)"}]"#,
        r#"[{"label":"x","url":"data:text/html,x"}]"#,
    ] {
        set(&db, "site_menu", bad);
        super::WARNINGS.with(|w| w.borrow_mut().clear());
        let (status, home) = get(&db, "/");
        assert_eq!(status, 200);
        assert!(links(&home).is_empty(), "{bad}");
        let logged = super::WARNINGS.with(|w| w.borrow().join("\n"));
        assert!(
            logged.contains("settings.bad_value key=site_menu"),
            "{logged}"
        );
    }
}

/// A page the menu links that is unpublished or trashed drops out, logged, and the page still
/// renders.
#[test]
fn a_page_that_is_gone_drops_out() {
    let db = site();
    let about = add(&db, page("about", "About"));
    let gone = add(
        &db,
        Add {
            status: PostStatus::Draft,
            ..page("draft-page", "Draft")
        },
    );
    set(
        &db,
        "site_menu",
        &format!(
            r#"[{{"page":{}}},{{"page":{}}},{{"page":999}}]"#,
            gone.0, about.0
        ),
    );
    super::WARNINGS.with(|w| w.borrow_mut().clear());
    let (status, home) = get(&db, "/");
    assert_eq!(status, 200);
    assert_eq!(links(&home), [r#"href="/about">About"#]);
    let logged = super::WARNINGS.with(|w| w.borrow().join("\n"));
    assert!(
        logged.contains(&format!("menu.page_missing id={}", gone.0)),
        "{logged}"
    );
    assert!(logged.contains("menu.page_missing id=999"), "{logged}");
    run(db.trash_post(about, T0 + 1)).unwrap();
    let (status, home) = get(&db, "/");
    assert_eq!(status, 200);
    assert!(links(&home).is_empty());
}

/// A menu page taken down is left out even while a translation of it lives: the translation
/// stands in only for a live item (#449 review). The admin's list agrees (it reads the item).
#[test]
fn a_page_taken_down_drops_out_though_its_translation_lives() {
    let db = site();
    let about = add(&db, page("about", "About"));
    add(
        &db,
        Add {
            group: Some(about),
            ..Add {
                lang: "vi".to_owned(),
                ..page("gioi-thieu", "Gioi thieu")
            }
        },
    );
    set(&db, "site_menu", &format!(r#"[{{"page":{}}}]"#, about.0));
    assert_eq!(links(&get(&db, "/").1), [r#"href="/about">About"#]);
    assert_eq!(
        links(&get(&db, "/vi/").1),
        [r#"href="/vi/gioi-thieu">Gioi thieu"#],
        "a live item links its page's own language"
    );
    run(db.trash_post(about, T0 + 1)).unwrap();
    assert!(links(&get(&db, "/").1).is_empty(), "trashed: gone here");
    assert!(
        links(&get(&db, "/vi/").1).is_empty(),
        "and on the translation's language too"
    );
}
