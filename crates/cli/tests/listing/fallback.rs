//! Migration 0028: no fallback row (`native = 0`) while multilang is `"by_lang"`; while off the
//! main language's fallbacks are built once (`listing_fallbacks`). Each case checks the three
//! tables against the rule's derivation ([`drift`], which also checks the marks) after every
//! step, on real SQLite with every migration applied.

use super::plan::statements;
use super::rule::{Site, base, db_until, drift, merge_tags, migration_sql, snapshot};
use rusqlite::{Connection, StatementStatus};

const MIGRATION: &str = "0028_listing_no_fallback.sql";

fn n(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn fallback_rows(conn: &Connection) -> i64 {
    n(
        conn,
        "SELECT (SELECT COUNT(*) FROM listing WHERE native = 0) \
         + (SELECT COUNT(*) FROM tag_listing WHERE native = 0)",
    )
}

fn marks(conn: &Connection) -> Vec<String> {
    let mut st = conn
        .prepare("SELECT lang FROM listing_fallbacks ORDER BY lang")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn clean(conn: &Connection, site: &Site, what: &str) {
    let d = drift(conn, &site.langs());
    assert!(d.is_empty(), "{what}: {d:#?}");
}

/// Posts 1..=6 in three groups: group 1 en+vi, group 2 en only, group 3 vi only; tags 1-3 on
/// each, series 1 on posts 1 and 2. Languages en, vi, fr.
fn site(conn: &Connection, mode: &str) -> Site {
    base(conn);
    let mut site = Site::default();
    site.set(
        conn,
        "site_languages",
        Some("[\"en\",\"vi\",\"fr\"]".into()),
    );
    site.set(conn, "multilang", Some(format!("\"{mode}\"")));
    conn.execute_batch(
        "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at, series_id, series_position) \
         VALUES (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', 'm', 'h', 0, 0, 1, 1), \
           (2, 'post', 1, 'vi', 'b', 'published', 2, 1, 't', 'm', 'h', 0, 0, 1, 2), \
           (3, 'post', 2, 'en', 'c', 'published', 3, 2, 't', 'm', 'h', 0, 0, NULL, NULL), \
           (4, 'post', 3, 'vi', 'd', 'published', 4, 2, 't', 'm', 'h', 0, 0, NULL, NULL), \
           (5, 'post', 2, 'fr', 'e', 'draft', 5, 3, 't', 'm', 'h', 0, 0, NULL, NULL), \
           (6, 'post', 3, 'en', 'f', 'draft', 6, 3, 't', 'm', 'h', 0, 0, NULL, NULL); \
         INSERT INTO post_tags (post_id, tag_id) SELECT p.id, t.id FROM posts p CROSS JOIN tags t WHERE t.id <= 3;",
    )
    .unwrap();
    clean(conn, &site, "seeded");
    site
}

/// Every write a post goes through in the admin, `by_lang`: none leaves a fallback row, each
/// keeps the tables equal to the derivation.
#[test]
fn by_lang_writes_no_fallback_row() {
    let conn = db_until(None);
    let site = site(&conn, "by_lang");
    let steps = [
        (
            "publish fr",
            "UPDATE posts SET status = 'published' WHERE id = 5;",
        ),
        (
            "trash en of group 1",
            "UPDATE posts SET trashed_from = status, status = 'trashed' WHERE id = 1;",
        ),
        (
            "untrash it",
            "UPDATE posts SET status = trashed_from, trashed_from = NULL WHERE id = 1;",
        ),
        (
            "retag",
            "DELETE FROM post_tags WHERE post_id = 2 AND tag_id = 1; \
             INSERT INTO post_tags (post_id, tag_id) VALUES (2, 4), (2, 5);",
        ),
        (
            "move language vi -> fr",
            "UPDATE posts SET lang = 'fr' WHERE id = 4;",
        ),
        ("move it back", "UPDATE posts SET lang = 'vi' WHERE id = 4;"),
        (
            "series change",
            "UPDATE posts SET series_id = 2 WHERE id = 2;",
        ),
        (
            "series cleared",
            "UPDATE posts SET series_id = NULL WHERE id = 1;",
        ),
        (
            "unpublish",
            "UPDATE posts SET status = 'draft' WHERE id = 3;",
        ),
        (
            "delete",
            "DELETE FROM post_tags WHERE post_id = 4; DELETE FROM posts WHERE id = 4;",
        ),
        (
            "publish draft en in group 3",
            "UPDATE posts SET status = 'published' WHERE id = 6;",
        ),
        (
            "move group",
            "UPDATE posts SET translation_group = 2 WHERE id = 2;",
        ),
    ];
    for (what, sql) in steps {
        conn.execute_batch(sql).unwrap();
        assert_eq!(fallback_rows(&conn), 0, "{what}");
        clean(&conn, &site, what);
    }
    merge_tags(&conn, 2, 1);
    assert_eq!(fallback_rows(&conn), 0, "tag merge");
    clean(&conn, &site, "tag merge");
    assert!(marks(&conn).is_empty());
}

/// The flips and a main-language change in each mode, with posts written in between.
#[test]
fn flips_and_main_language_changes() {
    let conn = db_until(None);
    let mut site = site(&conn, "by_lang");
    let check = |site: &Site, what: &str, want_marks: &[&str]| {
        clean(&conn, site, what);
        assert_eq!(marks(&conn), want_marks, "{what}");
    };
    // by_lang: a new main language builds native rows only.
    site.set(&conn, "site_lang", Some("\"vi\"".into()));
    assert_eq!(fallback_rows(&conn), 0);
    check(&site, "main vi while by_lang", &[]);
    site.set(&conn, "site_lang", Some("\"en\"".into()));
    // by_lang -> off: en's fallbacks (group 3, post 4) built and marked; vi and fr freeze.
    site.set(&conn, "multilang", Some("\"off\"".into()));
    assert_eq!(
        n(
            &conn,
            "SELECT post_id FROM listing WHERE lang = 'en' AND grp = 3 AND native = 0"
        ),
        4
    );
    check(&site, "by_lang -> off", &["en"]);
    // A write while off: a vi-only group gets an en fallback at once.
    conn.execute_batch(
        "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) \
         VALUES (7, 'post', 7, 'vi', 'g', 'published', 7, 1, 't', 'm', 'h', 0, 0); \
         INSERT INTO post_tags (post_id, tag_id) VALUES (7, 1);",
    )
    .unwrap();
    check(&site, "publish vi while off", &["en"]);
    // Main vi while off: en freezes with its fallbacks and mark; vi (frozen, native rows only)
    // thaws from the dirty set and its missing fallbacks are built.
    site.set(&conn, "site_lang", Some("\"vi\"".into()));
    check(&site, "main vi while off", &["en", "vi"]);
    assert!(
        n(
            &conn,
            "SELECT COUNT(*) FROM listing WHERE lang = 'en' AND native = 0"
        ) > 0
    );
    conn.execute_batch("UPDATE posts SET pinned = 1 WHERE id = 3;")
        .unwrap();
    // off -> by_lang: every fallback goes, the frozen en's included, and the marks.
    site.set(&conn, "multilang", Some("\"by_lang\"".into()));
    assert_eq!(fallback_rows(&conn), 0);
    check(&site, "off -> by_lang", &[]);
    // Back to off with en main again: its mark went with the purge, so it is rebuilt.
    site.set(&conn, "site_lang", Some("\"en\"".into()));
    site.set(&conn, "multilang", Some("\"off\"".into()));
    check(&site, "by_lang -> off, en again", &["en"]);
    // Editing the stored list while off writes nothing.
    let before = snapshot(&conn);
    site.set(
        &conn,
        "site_languages",
        Some("[\"en\",\"vi\",\"fr\",\"de\"]".into()),
    );
    assert_eq!(snapshot(&conn), before, "site_languages edit while off");
    check(&site, "site_languages edit while off", &["en"]);
    // A multilang row deleted is off too; set again to by_lang purges.
    site.set(&conn, "multilang", None);
    check(&site, "multilang deleted", &["en"]);
    site.set(&conn, "multilang", Some("\"by_lang\"".into()));
    assert_eq!(fallback_rows(&conn), 0);
    check(&site, "by_lang again", &[]);
}

/// VM steps of `sql` (trigger programs included).
fn steps(conn: &Connection, sql: &str) -> i64 {
    statements(sql)
        .iter()
        .map(|one| {
            let mut st = conn.prepare(one).unwrap();
            st.raw_execute().unwrap();
            i64::from(st.get_status(StatementStatus::VmStep))
        })
        .sum()
}

/// `posts` published posts in groups of two (en, vi), 3 tags each.
fn sized(posts: usize, mode: &str) -> (Connection, Site) {
    let conn = db_until(None);
    base(&conn);
    let mut site = Site::default();
    site.set(&conn, "site_languages", Some("[\"en\",\"vi\"]".into()));
    site.set(&conn, "multilang", Some(format!("\"{mode}\"")));
    conn.execute_batch(&format!(
        "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < {posts}) \
           INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) \
           SELECT i, 'post', (i + 1) / 2, CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, \
           'p' || i, 'published', i, 1, 't', 'm', 'h', i, i FROM k; \
         INSERT INTO post_tags (post_id, tag_id) SELECT id, id % 6 + 1 FROM posts;"
    ))
    .unwrap();
    (conn, site)
}

/// With nothing to build (off and marked, or `by_lang` with no mark), a language save reads
/// the list and the marks only: the same VM steps at 200 and at 4,000 posts.
#[test]
fn nothing_to_build_reads_no_post() {
    let mut seen = Vec::new();
    for posts in [200, 4_000] {
        let (conn, site) = sized(posts, "off");
        assert_eq!(marks(&conn), ["en"]);
        let off = steps(
            &conn,
            "UPDATE settings SET value_json = '[\"en\",\"vi\",\"de\"]' WHERE key = 'site_languages';",
        );
        clean(&conn, &site, "off edit");
        let (conn, site) = sized(posts, "by_lang");
        let on = steps(
            &conn,
            "UPDATE settings SET value_json = '[\"vi\",\"en\"]' WHERE key = 'site_languages';",
        );
        clean(&conn, &site, "by_lang save");
        seen.push((posts, off, on));
    }
    println!("posts, steps off edit, steps by_lang save: {seen:?}");
    assert_eq!(seen[0].1, seen[1].1, "off and built: {seen:?}");
    assert_eq!(seen[0].2, seen[1].2, "by_lang: {seen:?}");
}

/// A site in the shape 0028 finds: `by_lang` with fallbacks written by the old triggers. The
/// migration deletes them (counters follow), a second run writes nothing.
#[test]
fn migration_purges_a_by_lang_site_once() {
    let conn = db_until(Some(MIGRATION));
    let site = site(&conn, "by_lang");
    conn.execute_batch(
        "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) \
         VALUES (8, 'post', 8, 'fr', 'h', 'published', 8, 1, 't', 'm', 'h', 0, 0);",
    )
    .unwrap();
    let before = fallback_rows(&conn);
    assert!(before > 10, "the old triggers wrote fallbacks: {before}");
    conn.execute_batch(&migration_sql(MIGRATION)).unwrap();
    assert_eq!(fallback_rows(&conn), 0);
    assert!(marks(&conn).is_empty());
    clean(&conn, &site, "migrated");
    let changes = conn.total_changes();
    conn.execute_batch(&migration_sql(MIGRATION)).unwrap();
    assert_eq!(conn.total_changes(), changes, "second run writes nothing");
}

/// Off sites keep every row; each built language (main and frozen) is marked, a main language
/// whose rows cover every group (no fallback row at all) included.
#[test]
fn migration_marks_an_off_site_and_keeps_its_rows() {
    for full in [false, true] {
        let conn = db_until(Some(MIGRATION));
        let mut site = site(&conn, "by_lang");
        if full {
            // Every group has an en post: en holds no fallback row.
            conn.execute_batch("UPDATE posts SET status = 'published' WHERE id = 6;")
                .unwrap();
        }
        site.set(&conn, "multilang", Some("\"off\"".into()));
        let rows = snapshot(&conn);
        conn.execute_batch(&migration_sql(MIGRATION)).unwrap();
        assert_eq!(snapshot(&conn), rows, "full={full}: rows untouched");
        assert_eq!(marks(&conn), ["en", "fr", "vi"], "full={full}");
        clean(&conn, &site, "migrated off");
        let changes = conn.total_changes();
        conn.execute_batch(&migration_sql(MIGRATION)).unwrap();
        assert_eq!(conn.total_changes(), changes, "full={full}: second run");
        // Turning by_lang on purges the frozen languages' fallbacks too.
        site.set(&conn, "multilang", Some("\"by_lang\"".into()));
        assert_eq!(fallback_rows(&conn), 0);
        clean(&conn, &site, "by_lang after migration");
    }
}
