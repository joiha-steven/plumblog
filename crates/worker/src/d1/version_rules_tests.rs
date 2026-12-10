//! The content-version triggers (migration 0039) on real SQLite with every migration in
//! `migrations/` applied: every table and column is classified in `version_rules`, the schema
//! holds exactly the triggers the rules make, and writes move the version when, and only
//! when, readers can see them: once per statement however many rows it changes.

use std::collections::BTreeSet;

use rusqlite::Connection;

use super::posts::PUBLISH_ONE_SQL;
use super::version_rules::{Class, TABLES, all_triggers};

/// Every file of `migrations/`, in order: a new migration is checked without being listed.
fn migrations() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sql"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&p).unwrap())
        })
        .collect()
}

fn migrate(c: &Connection) {
    for (name, sql) in migrations() {
        c.execute_batch(&sql)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// A fresh database with every migration, foreign keys on (as D1 has them).
fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    migrate(&c);
    c.execute_batch(
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
         VALUES (1, 'u', 'u', 'U', 'owner', 0, 0); \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60) \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
         author_id, title, markdown, html, created_at, updated_at) \
         SELECT i, 'post', i, 'en', 's' || i, \
         CASE WHEN i > 50 THEN 'draft' ELSE 'published' END, \
         CASE WHEN i > 50 THEN NULL ELSE i END, 1, 't', 'm', 'h', i, i FROM n; \
         INSERT INTO tags (id, slug, name) VALUES (1, 'a', 'A'), (2, 'b', 'B'); \
         INSERT INTO post_tags (post_id, tag_id) SELECT id, 1 FROM posts; \
         INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at, uploaded_by) \
         VALUES (7, 'o/7.jpg', 'image/jpeg', 1, 4, 3, 0, 1), (8, 'o/8.jpg', 'image/jpeg', 1, 4, 3, 0, 1); \
         INSERT INTO post_media (post_id, media_id) VALUES (1, 7), (55, 8);",
    )
    .unwrap();
    c
}

fn version(c: &Connection) -> i64 {
    c.query_row("SELECT content_version FROM site", [], |r| r.get(0))
        .unwrap()
}

/// How far `sql` moves the version.
fn moved(c: &Connection, sql: &str) -> i64 {
    let v = version(c);
    c.execute_batch(sql).unwrap();
    version(c) - v
}

fn names(c: &Connection, sql: &str) -> BTreeSet<String> {
    let mut st = c.prepare(sql).unwrap();
    st.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn squash(sql: &str) -> String {
    sql.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(';')
        .to_owned()
}

#[test]
fn every_table_is_classified_as_seen_by_readers_or_not() {
    let c = Connection::open_in_memory().unwrap();
    migrate(&c);
    let schema = names(
        &c,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' \
         ESCAPE '\\' AND name NOT LIKE '\\_cf\\_%' ESCAPE '\\' AND name NOT LIKE 'posts\\_fts%' \
         ESCAPE '\\'",
    );
    let listed: Vec<&str> = TABLES.iter().map(|(t, _)| *t).collect();
    let mut sorted = listed.clone();
    sorted.sort_unstable();
    assert_eq!(listed, sorted, "keep version_rules::TABLES in name order");
    let listed: BTreeSet<String> = listed.into_iter().map(str::to_owned).collect();
    let new: Vec<_> = schema.difference(&listed).collect();
    let gone: Vec<_> = listed.difference(&schema).collect();
    assert!(
        new.is_empty(),
        "tables with no class in crates/worker/src/d1/version_rules.rs: {new:?}. Add each as \
         Class::Reader (with its triggers, in a new migration) or Class::Hidden (with why)"
    );
    assert!(
        gone.is_empty(),
        "classified tables the schema no longer has: {gone:?}"
    );
    for (table, class) in TABLES {
        if let Class::Hidden(why) = class {
            assert!(why.len() > 10, "{table}: say why readers never see it");
        }
    }
}

#[test]
fn every_column_of_a_reader_table_is_watched_or_ignored() {
    let c = Connection::open_in_memory().unwrap();
    migrate(&c);
    for (table, class) in TABLES {
        let Class::Reader(rule) = class else { continue };
        let cols = names(
            &c,
            &format!("SELECT name FROM pragma_table_info('{table}')"),
        );
        let watched: BTreeSet<String> = rule.watched.iter().map(|s| (*s).to_owned()).collect();
        let ignored: BTreeSet<String> = rule.ignored.iter().map(|s| (*s).to_owned()).collect();
        assert!(
            watched.is_disjoint(&ignored),
            "{table}: a column is both watched and ignored"
        );
        let named: BTreeSet<String> = watched.union(&ignored).cloned().collect();
        assert_eq!(
            cols, named,
            "{table}: every column must be in its rule's watched (readers see it) or ignored list"
        );
    }
}

#[test]
fn the_schema_holds_exactly_the_triggers_the_rules_make() {
    let c = Connection::open_in_memory().unwrap();
    migrate(&c);
    let mut st = c
        .prepare("SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'version\\_%' ESCAPE '\\' ORDER BY name")
        .unwrap();
    let mut have: Vec<String> = st
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|s| squash(&s.unwrap()))
        .collect();
    // SQLite stores a trigger's SQL without its `IF NOT EXISTS`.
    let mut want: Vec<String> = all_triggers()
        .iter()
        .map(|s| squash(&s.replacen(" IF NOT EXISTS", "", 1)))
        .collect();
    have.sort();
    want.sort();
    assert_eq!(
        have, want,
        "the version triggers differ from version_rules: a rule changed with no migration \
         (drop and recreate the trigger there; `print_version_triggers` prints them)"
    );
}

/// `cargo test -p plumblog-worker print_version_triggers -- --ignored --nocapture`: the
/// triggers as a migration's SQL.
#[test]
#[ignore = "prints the triggers for a migration"]
fn print_version_triggers() {
    for t in all_triggers() {
        println!("{t};\n");
    }
}

#[test]
fn a_published_post_edit_bumps_once_and_a_draft_edit_never() {
    let c = db();
    assert_eq!(moved(&c, "UPDATE posts SET title = 'new' WHERE id = 1"), 1);
    assert_eq!(
        moved(&c, "UPDATE posts SET title = 'new' WHERE id = 1"),
        0,
        "no-op"
    );
    assert_eq!(
        moved(
            &c,
            "UPDATE posts SET updated_at = 99, version = version + 1, word_goal = 5 WHERE id = 1"
        ),
        0,
        "columns readers do not see"
    );
    assert_eq!(
        moved(
            &c,
            "UPDATE posts SET title = 'x', markdown = 'y' WHERE id = 55"
        ),
        0,
        "draft"
    );
    assert_eq!(
        moved(&c, "INSERT INTO post_tags (post_id, tag_id) VALUES (55, 2)"),
        0,
        "a draft's tag"
    );
    assert_eq!(
        moved(
            &c,
            "UPDATE posts SET status = 'published', published_at = 1 WHERE id = 55"
        ),
        1
    );
    assert_eq!(
        moved(
            &c,
            "UPDATE posts SET status = 'draft', published_at = NULL WHERE id = 55"
        ),
        1
    );
    assert_eq!(
        moved(&c, "INSERT INTO post_tags (post_id, tag_id) VALUES (2, 2)"),
        1,
        "a live post's tag"
    );
}

#[test]
fn one_statement_bumps_once_however_many_rows_it_changes() {
    let c = db();
    assert_eq!(
        moved(&c, "UPDATE posts SET title = title || '!'"),
        1,
        "50 live posts"
    );
    assert_eq!(
        moved(&c, "UPDATE media SET alt = 'all'"),
        1,
        "2 items, 1 in a live post"
    );
    // Rows whose change also writes derived tables (tag_listing, tag_counts) between one
    // row's trigger and the next bump once each: more writes, never a missed one.
    assert_eq!(
        moved(&c, "DELETE FROM post_tags WHERE tag_id = 1"),
        50,
        "50 live links of 60"
    );
    assert_eq!(
        moved(
            &c,
            "BEGIN; UPDATE posts SET title = 'a' WHERE id = 3; UPDATE posts SET title = 'b' WHERE id = 4; COMMIT"
        ),
        2,
        "two statements of one batch each bump"
    );
    // The queue statements of a write's batch test `changes() = 1` right after it: the
    // trigger's own write must not count.
    c.execute_batch("UPDATE posts SET title = 'c' WHERE id = 5")
        .unwrap();
    assert_eq!(
        c.query_row("SELECT changes()", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn a_new_connection_counting_from_zero_still_bumps() {
    // total_changes() restarts at 0 on each connection; the time in the mark keeps a fresh
    // connection's first statement from matching the mark an earlier one left.
    let dir = std::env::temp_dir().join(format!("pb-version-{}", std::process::id()));
    let _ = std::fs::remove_file(&dir);
    let open = || {
        let c = Connection::open(&dir).unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        c
    };
    {
        let c = open();
        migrate(&c);
        c.execute_batch(
            "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
             VALUES (1, 'u', 'u', 'U', 'owner', 0, 0); \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
             author_id, title, markdown, html, created_at, updated_at) \
             VALUES (1, 'post', 1, 'en', 's', 'published', 1, 1, 't', 'm', 'h', 0, 0);",
        )
        .unwrap();
    }
    let mut last = None;
    for n in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(3));
        let c = open();
        // n + 2 hidden writes: each run's count reaches the mark the run before left.
        for k in 0..n + 2 {
            c.execute(
                &format!("UPDATE posts SET word_goal = {k} WHERE id = 1"),
                [],
            )
            .unwrap();
        }
        assert_eq!(
            moved(&c, &format!("UPDATE posts SET title = 'n{n}' WHERE id = 1")),
            1,
            "run {n}"
        );
        let mark: String = c
            .query_row("SELECT version_mark FROM site", [], |r| r.get(0))
            .unwrap();
        assert_ne!(Some(mark.clone()), last);
        last = Some(mark);
    }
    std::fs::remove_file(&dir).unwrap();
}

#[test]
fn comments_bump_only_while_approved_including_replies_removed_by_the_cascade() {
    let c = db();
    let add = |id: i64, parent: &str, status: &str| {
        format!(
            "INSERT INTO comments (id, post_id, parent_id, author_name, body, status, created_at) \
             VALUES ({id}, 1, {parent}, 'a', 'b', '{status}', 0)"
        )
    };
    assert_eq!(moved(&c, &add(1, "NULL", "pending")), 0);
    assert_eq!(moved(&c, &add(2, "1", "approved")), 1);
    assert_eq!(
        moved(&c, "UPDATE comments SET status = 'spam' WHERE id = 1"),
        0
    );
    assert_eq!(
        moved(&c, "DELETE FROM comments WHERE id = 1"),
        1,
        "its approved reply goes too"
    );
    assert_eq!(
        c.query_row("SELECT COUNT(*) FROM comments", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn media_bumps_only_when_a_reader_can_see_it() {
    let c = db();
    assert_eq!(
        moved(
            &c,
            "UPDATE media SET alt = 'x', variants_json = '[1]' WHERE id = 8"
        ),
        0,
        "in a draft only"
    );
    assert_eq!(
        moved(
            &c,
            "UPDATE media SET clean_run = 'r', stripped = 1 WHERE id = 7"
        ),
        0,
        "hidden columns"
    );
    assert_eq!(
        moved(&c, "UPDATE media SET alt = 'y' WHERE id = 7"),
        1,
        "in a live post"
    );
    assert_eq!(
        moved(&c, "UPDATE media SET bytes = 12345 WHERE id = 7"),
        1,
        "its size: the card picks a cover by it"
    );
    c.execute_batch("INSERT INTO settings (key, value_json, updated_at) VALUES ('site_icon', '\"/media/8/i.png\"', 0)")
        .unwrap();
    assert_eq!(
        moved(&c, "UPDATE media SET alt = 'z' WHERE id = 8"),
        1,
        "the site icon"
    );
}

#[test]
fn settings_options_redirects_and_taxa_bump_on_real_changes_only() {
    let c = db();
    let put = "INSERT INTO settings (key, value_json, updated_at) VALUES ('site_title', '\"A\"', 1) \
               ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at";
    assert_eq!(moved(&c, put), 1);
    assert_eq!(
        moved(&c, &put.replace("1)", "2)")),
        0,
        "same value, new time"
    );
    assert_eq!(
        moved(&c, "DELETE FROM settings WHERE key = 'site_title'"),
        1
    );
    assert_eq!(
        moved(
            &c,
            "INSERT INTO redirects (from_path, to_path, created_at) VALUES ('/a', '/b', 0)"
        ),
        1
    );
    assert_eq!(moved(&c, "UPDATE redirects SET created_at = 5"), 0);
    assert_eq!(
        moved(&c, "INSERT INTO tags (id, slug, name) VALUES (3, 'c', 'C')"),
        0,
        "a new tag is on no page"
    );
    assert_eq!(
        moved(&c, "UPDATE tags SET name = 'Cee' WHERE id = 3"),
        0,
        "a tag on no published post is on no page"
    );
    assert_eq!(
        moved(&c, "UPDATE tags SET name = 'Ay' WHERE id = 1"),
        1,
        "a tag of published posts is"
    );
    for key in ["site_id", "update_probe", "owner_reset_hash"] {
        let put =
            format!("INSERT INTO settings (key, value_json, updated_at) VALUES ('{key}', '1', 0)");
        assert_eq!(moved(&c, &put), 0, "{key}: no reader page shows it");
        let del = format!("DELETE FROM settings WHERE key = '{key}'");
        assert_eq!(moved(&c, &del), 0, "{key}");
    }
    assert_eq!(
        moved(&c, "UPDATE users SET password_hash = 'h', updated_at = 9"),
        0
    );
    assert_eq!(moved(&c, "UPDATE users SET display_name = 'Una'"), 1);
}

#[test]
fn the_site_row_bumps_for_packages_once_even_when_the_statement_bumps_too() {
    let c = db();
    assert_eq!(moved(&c, "UPDATE site SET theme_package = 'a/b@1#x'"), 1);
    assert_eq!(
        moved(
            &c,
            "UPDATE site SET theme_package = NULL, content_version = content_version + 1"
        ),
        1
    );
    assert_eq!(moved(&c, "UPDATE site SET plugin_packages = 'a/p@1#y'"), 1);
}

#[test]
fn scheduled_posts_keep_next_due_at_and_bump_when_they_go_live() {
    let c = db();
    let due = |c: &Connection| -> Option<i64> {
        c.query_row("SELECT next_due_at FROM site", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(due(&c), None);
    assert_eq!(
        moved(
            &c,
            "UPDATE posts SET status = 'scheduled', published_at = 500 WHERE id IN (51, 52)"
        ),
        0,
        "scheduling a draft shows nothing yet"
    );
    c.execute_batch("UPDATE posts SET published_at = 400 WHERE id = 52")
        .unwrap();
    assert_eq!(due(&c), Some(400));
    let v = version(&c);
    let version_of_52: i64 = c
        .query_row("SELECT version FROM posts WHERE id = 52", [], |r| r.get(0))
        .unwrap();
    c.execute(PUBLISH_ONE_SQL, rusqlite::params![52, version_of_52, 450])
        .unwrap();
    assert_eq!(version(&c) - v, 1, "going live bumps");
    assert_eq!(due(&c), Some(500), "the next one");
    c.execute_batch(
        "UPDATE posts SET status = 'trashed', trashed_from = 'scheduled' WHERE id = 51",
    )
    .unwrap();
    assert_eq!(due(&c), None);
}

/// `cond` with every `NEW.col` / `OLD.col` replaced by a literal, so it plans as a query.
fn bound(cond: &str) -> String {
    let mut out = String::new();
    let mut rest = cond;
    let next = |s: &str| [s.find("NEW."), s.find("OLD.")].into_iter().flatten().min();
    while let Some(at) = next(rest) {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 4..];
        let len = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(tail.len());
        out.push('1');
        rest = &tail[len..];
    }
    out.push_str(rest);
    out
}

/// Each trigger condition runs per row written, so every lookup in it must be an index seek
/// (the drill of 0039 found `id IN (OLD.post_id, NEW.post_id)` planned on `posts_admin`, a read
/// of every live post per link row). Settings and options are a few dozen rows: scanned.
#[test]
fn every_trigger_condition_seeks_an_index() {
    let c = db();
    for (table, class) in TABLES {
        let Class::Reader(rule) = class else { continue };
        for cond in [rule.insert, rule.update, rule.delete]
            .into_iter()
            .flatten()
        {
            let sql = format!("EXPLAIN QUERY PLAN SELECT 1 WHERE {}", bound(cond));
            let mut st = c
                .prepare(&sql)
                .unwrap_or_else(|e| panic!("{table}: {e}\n{sql}"));
            let plan: Vec<String> = st
                .query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            for step in &plan {
                let small = step.contains("settings")
                    || step.contains("extension_options")
                    || step == "SCAN CONSTANT ROW";
                assert!(
                    (small || !step.starts_with("SCAN")) && !step.contains("posts_admin"),
                    "{table}: `{step}` reads a whole table per row\n{cond}"
                );
            }
        }
    }
}

/// The settings the triggers skip are the store's internal keys plus the site id, no more.
#[test]
fn hidden_settings_match_the_store() {
    let mut want: Vec<&str> = plumblog_store::INTERNAL_SETTING_KEYS.to_vec();
    want.push(plumblog_store::SITE_ID_KEY);
    want.sort_unstable();
    let mut got: Vec<&str> = super::version_rules::HIDDEN_SETTINGS
        .trim_matches(|c| c == '(' || c == ')')
        .split(',')
        .map(|k| k.trim().trim_matches('\''))
        .collect();
    got.sort_unstable();
    assert_eq!(got, want);
}
