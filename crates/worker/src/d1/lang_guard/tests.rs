//! Plans and answers of the language guard's reads (`super`), on real SQLite.

/// The counters read has more than ten columns: `c10` must come after `c9`, not after
/// `c1` as the map's text order has them.
#[test]
fn columns_come_back_in_select_order() {
    let row: serde_json::Map<String, serde_json::Value> = (0..12)
        .map(|i| (format!("c{i}"), serde_json::Value::from(i)))
        .collect();
    let got: Vec<i64> = super::in_select_order(row)
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    assert_eq!(got, (0..12).collect::<Vec<i64>>());
}
use super::super::reader_sql::plans::{db, plan};

/// Small reads only: the counter rows of the asked languages, the home rows, and the posts
/// of an asked language not built yet by one seek of `posts_home`; never every post.
#[test]
fn counters_read_no_post_beyond_the_asked_languages() {
    let c = db();
    // `plan` binds one value per `?`; this statement reuses ?1.
    let lines = plan(&c, &super::COUNTERS.replace("?1", r#"'["en","de"]'"#));
    let all = lines.join("\n");
    assert!(
        all.contains(
            "SEARCH posts USING COVERING INDEX posts_home (status=? AND kind=? AND lang=?)"
        ),
        "{all}"
    );
    assert!(!lines.iter().any(|l| l.starts_with("SCAN posts")), "{all}");
}

/// The clash check reads the live posts once by index and finds a slug through an automatic
/// index, not by reading the set again per row.
#[test]
fn slug_clashes_read_the_live_posts_once() {
    let c = db();
    let lines = plan(&c, &super::SLUG_CLASHES.replace("?1", "50"));
    let all = lines.join("\n");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("SEARCH p USING INDEX posts_listing (status=? AND kind=?)")),
        "{all}"
    );
    assert!(!lines.iter().any(|l| l.starts_with("SCAN p")), "{all}");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("SEARCH b USING AUTOMATIC")),
        "{all}"
    );
    assert!(!all.contains("SCAN b"), "{all}");
}

/// The pairs: any two live posts or pages of different groups (or kinds) with one slug, in
/// any languages, a translation too; drafts never counted; a group's own post and page may
/// share one, a group's versions never clash.
#[test]
fn slug_clashes_pair_every_live_version_of_other_groups() {
    let c = db();
    c.execute_batch(
        "DELETE FROM posts; \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) VALUES \
           (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (2, 'post', 1, 'vi', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (3, 'post', 3, 'vi', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (4, 'post', 1, 'fr', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (5, 'post', 5, 'de', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (7, 'post', 7, 'vi', 'c', 'draft', NULL, 1, 't', 'm', 'h', 1, 1), \
           (8, 'post', 8, 'en', 'c', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (9, 'page', 9, 'de', 'c', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (10, 'page', 8, 'it', 'c', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (15, 'post', 15, 'fr', 'c', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1);",
    )
    .unwrap();
    // 2 and 1 are one group (`a`); post 4 (group 1) clashes with 3 and 5 at `x`; 3 and 5
    // are different groups; page 10 shares group 8 with post 8 (kinds differ: a clash, the
    // page and the post would both be at `/c`); the draft 7 is never one.
    assert_eq!(
        clashes(&c),
        [
            (3, 4),
            (3, 5),
            (4, 5),
            (8, 9),
            (8, 10),
            (8, 15),
            (9, 10),
            (9, 15),
            (10, 15)
        ]
    );
}

/// The posts of the pairs are read once each by primary key, never by scanning.
#[test]
fn clash_posts_are_read_by_primary_key() {
    let c = db();
    c.execute_batch(
        "DELETE FROM posts; \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) VALUES \
           (1, 'post', 1, 'en', 'a', 'published', 1, 1, 'One', 'm', 'h', 1, 1), \
           (2, 'post', 2, 'vi', 'a', 'published', 1, 1, 'Hai', 'm', 'h', 1, 1), \
           (3, 'post', 3, 'fr', 'z', 'published', 1, 1, 'Trois', 'm', 'h', 1, 1);",
    )
    .unwrap();
    let ids = super::clash_ids(&[[2, 3], [1, 2], [1, 3]]);
    assert_eq!(ids, [1, 2, 3], "each id once, smallest first");
    let sql = super::clash_posts_sql(ids.len());
    let mut st = c.prepare(&sql).unwrap();
    let got: Vec<(i64, String, String, String)> = st
        .query_map(rusqlite::params_from_iter(&ids), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let row = |i: i64, t: &str, s: &str, l: &str| (i, t.to_owned(), s.to_owned(), l.to_owned());
    assert_eq!(
        got,
        [
            row(1, "One", "a", "en"),
            row(2, "Hai", "a", "vi"),
            row(3, "Trois", "z", "fr")
        ]
    );
    let lines = plan(&c, &sql.replace('?', "1"));
    let all = lines.join("\n");
    assert!(all.contains("USING INTEGER PRIMARY KEY"), "{all}");
    assert!(!lines.iter().any(|l| l.starts_with("SCAN posts")), "{all}");
}

fn clashes(c: &rusqlite::Connection) -> Vec<(i64, i64)> {
    let mut st = c.prepare(super::SLUG_CLASHES).unwrap();
    st.query_map(rusqlite::params![50], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The reserved-slug check: one seek of `posts_lang_slug` per language and word, never a
/// scan of `posts`; and it finds a live post in any language.
#[test]
fn reserved_slugs_are_found_by_index() {
    let c = db();
    c.execute_batch(
        "DELETE FROM posts; \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) VALUES \
           (1, 'post', 1, 'en', 'fine', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (2, 'post', 2, 'vi', 'tag', 'draft', NULL, 1, 't', 'm', 'h', 1, 1), \
           (3, 'page', 3, 'fr', 'tag', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1);",
    )
    .unwrap();
    let sql = super::reserved_sql(2);
    let mut st = c.prepare(&sql).unwrap();
    let found: Vec<i64> = st
        .query_map(rusqlite::params!["tag", "series"], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(found, [3], "the draft is no loss, the scheduled page is");
    let lines = plan(&c, &sql.replace("?1", "'tag'").replace("?2", "'series'"));
    let all = lines.join("\n");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("SEARCH o USING INDEX posts_lang_slug (lang=? AND slug=?)")),
        "{all}"
    );
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("SCAN posts") || l.starts_with("SCAN o")),
        "{all}"
    );
}

/// `(slug, id, group, kind, lang)` of a post saved live; the language is for the reader of
/// the test: the probe does not use it.
fn post_clash(c: &rusqlite::Connection, p: (&str, i64, i64, &str, &str)) -> Option<i64> {
    let mut st = c.prepare(super::POST_SLUG_CLASH).unwrap();
    st.query_map(rusqlite::params![p.0, p.1, p.2, p.3], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .next()
}

/// Scheduled posts hold a slug as if live, so the check when one is scheduled is enough
/// (the cron publishes with none): 10 is a scheduled en `s`, 11, 12 a group with a
/// published vi `v` (served now) and a scheduled en `w` (served once published): both hold.
#[test]
fn post_slug_clash_counts_scheduled_posts() {
    let c = db();
    c.execute_batch(
        "DELETE FROM posts; \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) VALUES \
           (10, 'post', 10, 'en', 's', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1), \
           (11, 'post', 11, 'vi', 'v', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (12, 'post', 11, 'en', 'w', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1);",
    )
    .unwrap();
    // Published today, or scheduled too, at a scheduled post's slug.
    assert_eq!(post_clash(&c, ("s", 0, 0, "post", "vi")), Some(10));
    // A published vi post keeps its slug while its en version waits; the en one holds its.
    assert_eq!(post_clash(&c, ("v", 0, 0, "page", "fr")), Some(11));
    assert_eq!(post_clash(&c, ("w", 0, 0, "page", "fr")), Some(12));
    // A translation holds nothing yet, but trashing its group's main would make it the
    // holder: it is refused at a holder's slug of another group all the same.
    assert_eq!(post_clash(&c, ("s", 0, 11, "post", "fr")), Some(10));
    // Its own group's slugs are no clash.
    assert_eq!(post_clash(&c, ("v", 0, 11, "post", "fr")), None);
    // Off lists the same pairs when turned off or when the main language changes.
    c.execute_batch(
        "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) VALUES \
           (13, 'page', 13, 'de', 's', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1), \
           (14, 'post', 14, 'fr', 'v', 'published', 1, 1, 't', 'm', 'h', 1, 1);",
    )
    .unwrap();
    assert_eq!(clashes(&c), [(10, 13), (11, 14)]);
}

/// Any live post of another group, a translation too, in either order of saving: group 1 has
/// en `a` and vi `x` (a translation), group 3 only vi `b`, group 5 a page `p`, 7 a draft `d`.
#[test]
fn post_slug_clash_finds_any_live_post_of_another_group() {
    let c = db();
    c.execute_batch(
        "DELETE FROM posts; \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) VALUES \
           (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (2, 'post', 1, 'vi', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (3, 'post', 3, 'vi', 'b', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (5, 'page', 5, 'fr', 'p', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
           (7, 'post', 7, 'en', 'd', 'draft', NULL, 1, 't', 'm', 'h', 1, 1);",
    )
    .unwrap();
    // A new en post at a listed slug of any language, post or page.
    assert_eq!(post_clash(&c, ("a", 0, 0, "post", "en")), Some(1));
    assert_eq!(post_clash(&c, ("b", 0, 0, "post", "en")), Some(3));
    assert_eq!(post_clash(&c, ("p", 0, 0, "post", "en")), Some(5));
    // `x` is a translation: the reverse order (a new main after it) clashes too, and so
    // does a translation of another group (fr `x` of group 3 against vi `x` of group 1).
    assert_eq!(post_clash(&c, ("x", 0, 0, "post", "en")), Some(2));
    assert_eq!(post_clash(&c, ("x", 0, 3, "post", "fr")), Some(2));
    // A draft is not live.
    assert_eq!(post_clash(&c, ("d", 0, 0, "post", "en")), None);
    // A post never clashes with itself, nor with its own group's post of its kind.
    assert_eq!(post_clash(&c, ("a", 1, 1, "post", "en")), None);
    // A new vi translation in group 1 at `b`, group 3's: refused (it would be listed if
    // group 1's en post went).
    assert_eq!(post_clash(&c, ("b", 0, 1, "post", "vi")), Some(3));
    // Its own group's slug is no clash.
    assert_eq!(post_clash(&c, ("x", 0, 1, "post", "fr")), None);
    // A new page `a` (its own group) clashes with post 1.
    assert_eq!(post_clash(&c, ("a", 0, 0, "page", "en")), Some(1));
    // An original in another language is listed when its group has no en post.
    assert_eq!(post_clash(&c, ("a", 3, 3, "post", "vi")), Some(1));
}

/// One seek of `posts_lang_slug` per language of the site (a skip scan, `posts` has no
/// index on slug alone): never a scan of `posts`.
#[test]
fn post_slug_clash_reads_by_index() {
    let c = db();
    let lines = plan(
        &c,
        &super::POST_SLUG_CLASH
            .replace("?1", "'a'")
            .replace("?2", "0")
            .replace("?3", "0")
            .replace("?4", "'post'"),
    );
    let all = lines.join("\n");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("SEARCH o USING INDEX posts_lang_slug (lang=? AND slug=?)")),
        "{all}"
    );
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("SCAN posts") || l.starts_with("SCAN o")),
        "{all}"
    );
}

/// Every published post counts, in a listed language or not, and an asked language not built
/// yet has its own count and tag links.
#[test]
fn site_posts_counts_every_language() {
    let c = db();
    let row = |langs: &str| -> (i64, i64, i64) {
        c.query_row(
            &super::COUNTERS.replace("?1", &format!("'{langs}'")),
            [],
            |r| Ok((r.get(7)?, r.get(8)?, r.get(11)?)),
        )
        .unwrap()
    };
    // The fixture lists en only: its vi posts are in no counter.
    c.execute_batch("DELETE FROM settings WHERE key = 'site_languages'; DELETE FROM listing_counts WHERE lang <> 'en'").unwrap();
    let n = |lang: &str| -> i64 {
        c.query_row(
            "SELECT COUNT(*) FROM posts WHERE status = 'published' AND kind = 'post' AND lang = ?1",
            [lang],
            |r| r.get(0),
        )
        .unwrap()
    };
    let all: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM posts WHERE status = 'published' AND kind = 'post'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(n("vi") > 0);
    let (site, unbuilt, _) = row(r#"["en"]"#);
    assert_eq!(
        (site, unbuilt),
        (all, 0),
        "vi counts though it is not listed"
    );
    let (site, unbuilt, links) = row(r#"["en","vi"]"#);
    assert_eq!((site, unbuilt), (all, n("vi")), "vi is being added");
    let want: i64 = c.query_row("SELECT COUNT(*) FROM post_tags WHERE post_id IN (SELECT id FROM posts WHERE status = 'published' AND kind = 'post' AND lang = 'vi')", [], |r| r.get(0)).unwrap();
    assert_eq!(links, want);
}
