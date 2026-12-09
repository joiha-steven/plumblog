//! The footer menu (`site_footer_menu`) over the in-memory store: the default links while it
//! has no row, the owner's items, an empty menu, a bad stored value. The API's write rule is
//! `menu::bad_value`, shared with the main menu (tools/worker-test/menu-tags.test.mjs on D1).

use super::menu_items_tests::{page, set, site, tag};
use super::taxon_tests::{Add, T0, add, get, post};

/// Every link of the footer menu as written: `<a href=...>` up to its label; `None` when the
/// page prints no footer menu at all.
fn links(html: &str) -> Option<Vec<String>> {
    let foot = html.split("<footer class=\"wrap site-foot\"").nth(1)?;
    let nav = foot
        .split("<nav class=\"foot-links\" aria-label=\"Footer\">")
        .nth(1)?;
    Some(
        nav.split("</nav>")
            .next()
            .unwrap()
            .split("<a ")
            .skip(1)
            .map(|a| a.split_once("</a>").unwrap().0.to_owned())
            .collect(),
    )
}

/// No row: the footer's links from before the setting existed, so a site looks the same until
/// the owner edits it; an index with nothing to list is left out, the feed never is. A page that
/// reads no menu (the 404) shows them too.
#[test]
fn without_a_row_the_footer_lists_the_index_pages_and_the_feed() {
    let db = site();
    let travel = tag(&db, "travel", "Travel");
    add(
        &db,
        Add {
            tags: vec![travel],
            ..post("en", "trip", T0)
        },
    );
    let want = [
        r#"href="/tag">Tags"#,
        r#"href="/archive">Archive"#,
        r#"href="/feed.xml">RSS"#,
    ];
    assert_eq!(links(&get(&db, "/").1).unwrap(), want);
    let (status, missing) = get(&db, "/no-such-page");
    assert_eq!(status, 404);
    assert_eq!(links(&missing).unwrap(), want);
}

/// The owner's items in their order, each kind labelled as in the main menu, the index items by
/// the theme; a tag in both menus is read once and shows in both.
#[test]
fn the_owners_footer_menu_mixes_items_in_order() {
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
    set(&db, "site_menu", &format!(r#"[{{"tag":{}}}]"#, travel.0));
    set(
        &db,
        "site_footer_menu",
        &format!(
            r#"[{{"page":{}}},{{"index":"feed"}},{{"label":"GitHub","url":"https://github.com/x"}},{{"tag":{}}},{{"index":"series"}}]"#,
            about.0, travel.0
        ),
    );
    let (status, home) = get(&db, "/");
    assert_eq!(status, 200);
    assert_eq!(
        links(&home).unwrap(),
        [
            r#"href="/about">About me"#,
            r#"href="/feed.xml">RSS"#,
            r#"href="https://github.com/x" rel="noopener">GitHub"#,
            r#"href="/tag/travel">Travel"#,
        ],
        "no series yet: its index item is left out"
    );
    assert!(home.contains(r#"<nav class="site-nav" aria-label="Main">"#));
    let (_, about_page) = get(&db, "/about");
    assert_eq!(
        links(&about_page).unwrap()[0],
        r#"href="/about" aria-current="page">About me"#
    );
    // A page that reads no menu keeps the items that need no read.
    let (_, missing) = get(&db, "/no-such-page");
    assert_eq!(
        links(&missing).unwrap(),
        [
            r#"href="/feed.xml">RSS"#,
            r#"href="https://github.com/x" rel="noopener">GitHub"#,
        ]
    );
}

/// `[]` is no footer menu: no landmark, never an empty list; the credit stays.
#[test]
fn an_empty_footer_menu_prints_no_nav() {
    let db = site();
    set(&db, "site_footer_menu", "[]");
    let (status, home) = get(&db, "/");
    assert_eq!(status, 200);
    assert_eq!(links(&home), None);
    assert!(home.contains("class=\"foot-credit\""));
}

/// A bad stored value (written around the API) is logged and shows no footer menu.
#[test]
fn a_bad_footer_menu_is_logged_and_shows_nothing() {
    let db = site();
    set(&db, "site_footer_menu", r#"[{"index":"home"}]"#);
    super::WARNINGS.with(|w| w.borrow_mut().clear());
    let (status, home) = get(&db, "/");
    assert_eq!(status, 200);
    assert_eq!(links(&home), None);
    let logged = super::WARNINGS.with(|w| w.borrow().join("\n"));
    assert!(
        logged.contains("settings.bad_value key=site_footer_menu"),
        "{logged}"
    );
}

/// The write rule: the main menu's, index items included, for both settings.
#[test]
fn both_menus_take_index_items_and_refuse_unknown_ones() {
    use super::menu::bad_value;
    for key in ["site_menu", "site_footer_menu"] {
        assert_eq!(
            bad_value(key, r#"[{"index":"tags"},{"index":"feed"}]"#),
            None
        );
        assert!(bad_value(key, r#"[{"index":"home"}]"#).is_some(), "{key}");
        assert!(bad_value(key, r#"[{"index":1}]"#).is_some(), "{key}");
        assert!(
            bad_value(key, r#"[{"index":"feed"},{"index":"feed"}]"#).is_some(),
            "{key}"
        );
    }
}
