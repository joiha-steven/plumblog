//! The language switcher (`by_lang`: a post offers only the languages it has) and the table of
//! contents, over the in-memory store with the sample site
//! (en default, vi listed; `first-post` has a Vietnamese translation, `slow-mornings` has none).
//! tools/worker-test/switcher.test.mjs runs the same on D1.

use super::db::Db;
use super::tests_support::run;
use super::{Outcome, render, seed};
use plumblog_store::SettingsStore;
use plumblog_store::memory::MemoryStore;

fn get(db: &MemoryStore, path: &str) -> (u16, String) {
    match run(render(&Db(db), &Db(db), &Db(db), path, "")).unwrap() {
        Outcome::Page { status, body, .. } => (status, body),
        Outcome::Redirect(to) | Outcome::Stored(to) => (301, to),
        Outcome::TempRedirect(to) | Outcome::ExternalRedirect(to) => (302, to),
    }
}

fn site(languages: &str) -> MemoryStore {
    let db = MemoryStore::default();
    run(seed::sample_posts(&db)).unwrap();
    run(db.put_setting("site_languages", languages, 1)).unwrap();
    run(db.put_setting("multilang", "\"by_lang\"", 1)).unwrap();
    db
}

#[test]
fn a_one_language_site_has_no_switcher() {
    let db = site("[\"en\"]");
    assert!(!get(&db, "/first-post").1.contains("class=\"langs\""));
    assert!(!get(&db, "/").1.contains("class=\"langs\""));
}

#[test]
fn a_translated_post_links_both_ways() {
    let db = site("[\"en\",\"vi\"]");
    let en = get(&db, "/first-post").1;
    assert!(en.contains("<span lang=\"en\" aria-current=\"true\">English</span>"));
    assert!(en.contains(
        "<a lang=\"vi\" hreflang=\"vi\" href=\"/vi/bai-viet-dau-tien\">Ti\u{1ebf}ng Vi\u{1ec7}t</a>"
    ));
    let vi = get(&db, "/vi/bai-viet-dau-tien").1;
    assert!(vi.contains("<span lang=\"vi\" aria-current=\"true\">Ti\u{1ebf}ng Vi\u{1ec7}t</span>"));
    assert!(vi.contains("<a lang=\"en\" hreflang=\"en\" href=\"/first-post\">English</a>"));
}

/// `by_lang` is strict (decision 2026-12-05-by-lang-strict): a post offers only the languages it
/// has, with no link in place of a missing translation. Listings with no version in another
/// language link that language's home, which exists and is never a 404.
#[test]
fn an_untranslated_post_offers_no_other_language_and_lists_link_homes() {
    let db = site("[\"en\",\"vi\"]");
    let en = get(&db, "/slow-mornings").1;
    assert!(en.contains("<span lang=\"en\" aria-current=\"true\">English</span>"));
    assert!(!en.contains("href=\"/vi/slow-mornings\""), "no notice link");
    assert!(
        !en.contains("hreflang=\"vi\" href=\"/vi/\""),
        "no link to another home either"
    );
    let home = get(&db, "/").1;
    assert!(home.contains("hreflang=\"vi\" href=\"/vi/\">"));
    assert!(get(&db, "/vi/").1.contains("hreflang=\"en\" href=\"/\">"));
    // A tag page that only English has: the vi entry of its switcher is the vi home.
    let tag = get(&db, "/tag").1;
    let slug = tag
        .split("href=\"/tag/")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned();
    let (status, page) = get(&db, &format!("/tag/{slug}"));
    assert_eq!(status, 200);
    if !get(&db, &format!("/vi/tag/{slug}")).0.eq(&200) {
        assert!(page.contains("hreflang=\"vi\" href=\"/vi/\">"), "{slug}");
    }
}

#[test]
fn the_notice_page_is_gone() {
    let db = site("[\"en\",\"vi\"]");
    // The original under another language's prefix is a 404, never the original with a notice.
    assert_eq!(get(&db, "/vi/slow-mornings").0, 404);
    let map = get(&db, "/sitemap.xml").1;
    assert!(map.contains("https://blog.test/slow-mornings"));
    assert!(!map.contains("/vi/slow-mornings"));
}

#[test]
fn language_prefixed_paths_answer_404_for_anything_without_a_post() {
    let db = site("[\"en\",\"vi\"]");
    assert_eq!(get(&db, "/vi/no-such-post").0, 404, "unknown slug");
    assert_eq!(
        get(&db, "/fr/slow-mornings").0,
        404,
        "language the site does not list"
    );
    // The default language lives at the root; a post of another language is no guess there.
    assert_eq!(
        get(&db, "/en/slow-mornings"),
        (301, "/slow-mornings".to_owned())
    );
    assert_eq!(get(&db, "/bai-viet-dau-tien").0, 404);
    // A translated post is served as itself.
    let t = get(&db, "/vi/bai-viet-dau-tien").1;
    assert!(!t.contains("noindex"));
    assert_eq!(get(&db, "/fr/bai-viet-dau-tien").0, 404);
    // Even its original's slug under the prefix of the language that has the translation.
    assert_eq!(get(&db, "/vi/first-post").0, 404);
}

#[test]
fn three_languages_offer_only_the_versions_a_post_has() {
    let db = site("[\"en\",\"vi\",\"fr\"]");
    let en = get(&db, "/first-post").1;
    assert!(en.contains("hreflang=\"vi\" href=\"/vi/bai-viet-dau-tien\">"));
    assert!(!en.contains("href=\"/fr/first-post\""));
    assert!(
        !en.contains("hreflang=\"fr\""),
        "no French entry for a post with no French"
    );
    assert_eq!(get(&db, "/fr/first-post").0, 404);
    let vi = get(&db, "/vi/bai-viet-dau-tien").1;
    assert!(vi.contains("hreflang=\"en\" href=\"/first-post\">"));
    assert!(!vi.contains("hreflang=\"fr\""));
}

#[test]
fn a_post_with_three_headings_shows_a_contents_list() {
    let db = site("[\"en\",\"vi\"]");
    let html = get(&db, "/reading-on-screens").1;
    assert!(html.contains("<nav class=\"toc\" aria-labelledby=\"toc_title\">"));
    assert!(html.contains("<a href=\"#line-length\">Line length</a>"));
    assert!(html.contains("<h2 id=\"line-length\">"));
    assert!(html.contains("<a href=\"#contrast\">Contrast</a>"));
    // Under three headings, and none: no list.
    assert!(!get(&db, "/slow-mornings").1.contains("class=\"toc\""));
    assert!(!get(&db, "/why-small-tools").1.contains("class=\"toc\""));
}
