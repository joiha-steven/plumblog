//! The owner's main menu (`site_menu_tags`) in the reader's header, over the in-memory store.
//! tools/worker-test/menu-tags.test.mjs runs the same on D1.

use super::menu::parse_menu_tags;
use super::seed;
use super::taxon_tests::{Add, T0, add, get, post};
use super::tests_support::run;
use plumblog_model::TagId;
use plumblog_store::memory::MemoryStore;
use plumblog_store::{NewUser, PostStatus, SettingsStore, TaxonomyStore, UserStore};

fn site() -> MemoryStore {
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

fn tag(db: &MemoryStore, slug: &str, name: &str) -> TagId {
    run(db.ensure_tag(slug, name)).unwrap()
}

fn tagged(lang: &str, slug: &str, at: i64, tags: &[TagId]) -> Add {
    Add {
        tags: tags.to_vec(),
        ..post(lang, slug, at)
    }
}

fn set(db: &MemoryStore, ids: &str) {
    run(db.put_setting("site_menu_tags", ids, 9)).unwrap();
}

/// `(href, label, current)` of the header menu's site nav.
fn menu(html: &str) -> Vec<(String, String, bool)> {
    let Some(nav) = html.split("<nav class=\"site-nav\"").nth(1) else {
        return Vec::new();
    };
    nav.split("</nav>")
        .next()
        .unwrap()
        .split("<a href=\"")
        .skip(1)
        .map(|a| {
            let (href, rest) = a.split_once('"').unwrap();
            let current = rest.starts_with(" aria-current=\"page\"");
            let label = rest
                .split_once('>')
                .unwrap()
                .1
                .split_once("</a>")
                .unwrap()
                .0;
            (href.to_owned(), label.to_owned(), current)
        })
        .collect()
}

fn item(href: &str, label: &str, current: bool) -> (String, String, bool) {
    (href.to_owned(), label.to_owned(), current)
}

#[test]
fn the_setting_is_up_to_six_distinct_positive_ids() {
    let ids = |v: &[i64]| v.iter().map(|n| TagId(*n)).collect::<Vec<_>>();
    assert_eq!(parse_menu_tags("[]"), Some(vec![]));
    assert_eq!(parse_menu_tags(" [3, 1,2] "), Some(ids(&[3, 1, 2])));
    assert_eq!(
        parse_menu_tags("[1,2,3,4,5,6]"),
        Some(ids(&[1, 2, 3, 4, 5, 6]))
    );
    for bad in [
        "[1,2,3,4,5,6,7]",
        "[1,1]",
        "[0]",
        "[-1]",
        "[1.5]",
        "[\"1\"]",
        "[null]",
        "[true]",
        "[[1]]",
        "{}",
        "1",
        "\"x\"",
        "null",
        "[1,",
        "[1],\"x\":2",
        "[01]",
        "",
    ] {
        assert_eq!(parse_menu_tags(bad), None, "{bad:?}");
    }
}

#[test]
fn no_menu_until_set_and_a_bad_value_is_logged_and_ignored() {
    let db = site();
    let a = tag(&db, "a", "A");
    add(&db, tagged("en", "e1", T0, &[a]));
    assert!(menu(&get(&db, "/").1).is_empty());
    set(&db, &format!("[{},{}]", a.0, a.0));
    super::WARNINGS.with(|w| w.borrow_mut().clear());
    assert!(menu(&get(&db, "/").1).is_empty());
    let logged = super::WARNINGS.with(|w| w.borrow().join("\n"));
    assert!(
        logged.contains("settings.bad_value key=site_menu_tags"),
        "{logged}"
    );
    set(&db, "[]");
    assert!(menu(&get(&db, "/").1).is_empty());
}

#[test]
fn the_menu_is_the_owners_tags_in_the_owners_order() {
    let db = site();
    let (a, b) = (tag(&db, "a", "Alpha"), tag(&db, "b", "Beta"));
    add(&db, tagged("en", "e1", T0, &[a, b]));
    set(&db, &format!("[{},{}]", b.0, a.0));
    assert_eq!(
        menu(&get(&db, "/").1),
        [
            item("/tag/b", "Beta", false),
            item("/tag/a", "Alpha", false)
        ]
    );
    set(&db, &format!("[{},{}]", a.0, b.0));
    let (status, tag_page) = get(&db, "/tag/b");
    assert_eq!(status, 200);
    assert_eq!(
        menu(&tag_page),
        [item("/tag/a", "Alpha", false), item("/tag/b", "Beta", true)]
    );
    assert!(
        menu(&get(&db, "/e1").1).iter().all(|m| !m.2),
        "a post marks none"
    );
}

#[test]
fn a_deleted_tag_an_unused_tag_and_a_draft_only_tag_are_left_out() {
    let db = site();
    let (a, gone, unused, drafted) = (
        tag(&db, "a", "A"),
        tag(&db, "gone", "Gone"),
        tag(&db, "unused", "Unused"),
        tag(&db, "drafted", "Drafted"),
    );
    add(&db, tagged("en", "e1", T0, &[a, gone]));
    add(
        &db,
        Add {
            status: PostStatus::Draft,
            ..tagged("en", "e2", T0, &[drafted])
        },
    );
    set(
        &db,
        &format!("[{},{},{},{},{}]", unused.0, drafted.0, gone.0, a.0, 99_999),
    );
    assert_eq!(
        menu(&get(&db, "/").1)
            .iter()
            .map(|m| m.1.as_str())
            .collect::<Vec<_>>(),
        ["Gone", "A"]
    );
    run(db.delete_tag(gone)).unwrap();
    assert_eq!(
        menu(&get(&db, "/").1)
            .iter()
            .map(|m| m.1.as_str())
            .collect::<Vec<_>>(),
        ["A"]
    );
    assert_eq!(
        get(&db, "/tag/unused").0,
        404,
        "what the menu skips has no page"
    );
}

#[test]
fn each_language_shows_its_own_tags_by_lang() {
    let db = site();
    let (a, vi_only) = (tag(&db, "a", "A"), tag(&db, "chi-vi", "Chi vi"));
    add(&db, tagged("en", "e1", T0, &[a]));
    add(&db, tagged("vi", "v1", T0, &[a, vi_only]));
    set(&db, &format!("[{},{}]", vi_only.0, a.0));
    assert_eq!(menu(&get(&db, "/").1), [item("/tag/a", "A", false)]);
    assert_eq!(
        menu(&get(&db, "/vi/").1),
        [
            item("/vi/tag/chi-vi", "Chi vi", false),
            item("/vi/tag/a", "A", false)
        ]
    );
    assert_eq!(
        menu(&get(&db, "/vi/tag/a").1),
        [
            item("/vi/tag/chi-vi", "Chi vi", false),
            item("/vi/tag/a", "A", true)
        ]
    );
}

#[test]
fn in_one_language_every_address_is_unprefixed() {
    let db = site();
    let (a, other) = (tag(&db, "a", "A"), tag(&db, "other", "Other"));
    add(&db, tagged("en", "e1", T0, &[a]));
    add(&db, tagged("vi", "v1", T0, &[other]));
    run(db.put_setting("multilang", "\"off\"", 9)).unwrap();
    set(&db, &format!("[{},{}]", other.0, a.0));
    // The tag used only by an original written elsewhere has a page here, so it is listed.
    assert_eq!(get(&db, "/tag/other").0, 200);
    assert_eq!(
        menu(&get(&db, "/").1),
        [
            item("/tag/other", "Other", false),
            item("/tag/a", "A", false)
        ]
    );
}

/// The menu costs one read, and only on a page that prints it: a redirect, a feed, a document and
/// a 404 never ask, and a site without a menu never asks at all.
#[test]
fn only_a_page_that_prints_the_menu_reads_it() {
    use super::tests::{Fixture, get_from};
    let with = |ids: &[u32]| {
        Fixture::new(|_, s| {
            s.menu = super::menu::from_tags(ids.iter().map(|i| TagId(i64::from(*i))).collect());
        })
    };
    let f = with(&[1]);
    assert_eq!(get_from(&f, "/").0, 200);
    assert_eq!(f.menu_reads.get(), 1, "the home page asks once");
    for path in [
        "/feed.xml",
        "/sitemap.xml",
        "/robots.txt",
        "/no-such-post",
        "/no/such/path/at/all",
    ] {
        let f = with(&[1]);
        let _ = get_from(&f, path);
        assert_eq!(f.menu_reads.get(), 0, "{path} must not read the menu");
    }
    let none = with(&[]);
    assert_eq!(get_from(&none, "/").0, 200);
    assert_eq!(none.menu_reads.get(), 0, "no menu set: no read");
}

/// Sections in the header menu (Spring appends them to `site.nav`): each language's pages list
/// the sections that have a post in that language, from the page's own read.
#[test]
fn each_language_lists_the_sections_it_has_posts_in() {
    let db = site();
    let (both, en_only, vi_only, none) = (
        tag(&db, "both", "Both"),
        tag(&db, "en-only", "En only"),
        tag(&db, "vi-only", "Vi only"),
        tag(&db, "none", "None"),
    );
    add(&db, tagged("en", "e1", T0, &[both, en_only]));
    add(&db, tagged("vi", "v1", T0, &[both, vi_only]));
    run(db.set_sections(&[none, en_only, both, vi_only])).unwrap();
    let hrefs = |html: &str| menu(html).into_iter().map(|m| m.0).collect::<Vec<_>>();
    assert_eq!(hrefs(&get(&db, "/").1), ["/tag/en-only", "/tag/both"]);
    assert_eq!(
        hrefs(&get(&db, "/vi/").1),
        ["/vi/tag/both", "/vi/tag/vi-only"]
    );
    // A tag page is itself one of the links, marked current.
    let tag_page = menu(&get(&db, "/vi/tag/both").1);
    assert_eq!(tag_page.iter().filter(|m| m.2).count(), 1);
    // A site in one language has one menu: a translation read at its own address
    // (/v1, a vi post, rendered in vi) shows the same sections as the root, in the site's language
    // (menu_lang = the site language), and the tag a post of another language alone carries
    // has a page here, so it is listed. With multilang on, a page is never rendered in a
    // language other than its address's (no not-translated page), so the read always matches.
    run(db.put_setting("multilang", "\"off\"", 9)).unwrap();
    let one = ["/tag/en-only", "/tag/both", "/tag/vi-only"];
    assert_eq!(hrefs(&get(&db, "/").1), one);
    let (status, html) = get(&db, "/v1");
    assert_eq!(status, 200);
    assert_eq!(hrefs(&html), one);
}
