//! The language switcher, the not-translated page (`/<lang>/<slug>` for a site language with
//! no such post) and the table of contents, over the in-memory store with the sample site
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
        Outcome::TempRedirect(to) => (302, to),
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

#[test]
fn an_untranslated_post_links_to_the_notice_page_and_lists_never_do() {
    let db = site("[\"en\",\"vi\"]");
    let en = get(&db, "/slow-mornings").1;
    assert!(en.contains("rel=\"nofollow\" href=\"/vi/slow-mornings\">"));
    // Pages with no version in the other language go to that language's home.
    let home = get(&db, "/").1;
    assert!(home.contains("hreflang=\"vi\" href=\"/vi/\">"));
    assert!(get(&db, "/vi/").1.contains("hreflang=\"en\" href=\"/\">"));
}

#[test]
fn the_notice_page_shows_the_original_and_is_not_indexed() {
    let db = site("[\"en\",\"vi\"]");
    let (status, html) = get(&db, "/vi/slow-mornings");
    assert_eq!(status, 200);
    assert!(html.contains("<html lang=\"vi\""));
    assert!(html.contains("<article lang=\"en\">"));
    assert!(html.contains("B\u{e0}i n\u{e0}y ch\u{1b0}a \u{111}\u{1b0}\u{1ee3}c d\u{1ecb}ch sang Ti\u{1ebf}ng Vi\u{1ec7}t. \u{110}ang hi\u{1ec3}n th\u{1ecb} b\u{1ea3}n g\u{1ed1}c."));
    assert!(html.contains("<title>Slow mornings - Plum Notes</title>"));
    assert!(html.contains("<meta name=\"robots\" content=\"noindex\">"));
    assert!(html.contains("<link rel=\"canonical\" href=\"https://blog.test/slow-mornings\">"));
    assert!(!html.contains("hreflang=\"x-default\""));
    assert!(html.contains("<a lang=\"en\" hreflang=\"en\" href=\"/slow-mornings\">English</a>"));
    // Neither the original nor the notice gets the other's tags.
    assert!(!get(&db, "/slow-mornings").1.contains("noindex"));
    let map = get(&db, "/sitemap.xml").1;
    assert!(map.contains("https://blog.test/slow-mornings"));
    assert!(!map.contains("/vi/slow-mornings"));
}

#[test]
fn the_notice_route_answers_404_for_anything_else() {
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
    // A translated post is served as itself, never as a notice.
    let t = get(&db, "/vi/bai-viet-dau-tien").1;
    assert!(!t.contains("noindex"));
    // Only the default language's posts are originals: a translation's slug has no notice
    // under another prefix.
    assert_eq!(get(&db, "/fr/bai-viet-dau-tien").0, 404);
    // An original whose translation exists in that language redirects to it.
    assert_eq!(
        get(&db, "/vi/first-post"),
        (301, "/vi/bai-viet-dau-tien".to_owned())
    );
}

#[test]
fn three_languages_each_get_their_own_target() {
    let db = site("[\"en\",\"vi\",\"fr\"]");
    let en = get(&db, "/first-post").1;
    assert!(en.contains("hreflang=\"vi\" href=\"/vi/bai-viet-dau-tien\">"));
    assert!(en.contains("rel=\"nofollow\" href=\"/fr/first-post\">"));
    let (status, fr) = get(&db, "/fr/first-post");
    assert_eq!(status, 200);
    assert!(fr.contains("<html lang=\"fr\""));
    assert!(fr.contains("Not translated into Fran\u{e7}ais yet. Showing the original."));
    assert!(fr.contains("<link rel=\"canonical\" href=\"https://blog.test/first-post\">"));
    // The Vietnamese translation: English is its original, French shows that original.
    let vi = get(&db, "/vi/bai-viet-dau-tien").1;
    assert!(vi.contains("hreflang=\"en\" href=\"/first-post\">"));
    assert!(vi.contains("rel=\"nofollow\" href=\"/fr/first-post\">"));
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
