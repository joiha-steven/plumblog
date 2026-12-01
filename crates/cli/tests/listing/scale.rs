//! Migration 0019 at size: wall time and SQLite VM steps of applying it, of re-running it on a
//! migrated database, of adding a site language and of one publish, on real SQLite without
//! ANALYZE (like D1). Ignored: it takes minutes and its numbers are for reading, not gating
//! (the plans that keep them low are asserted in `plan`). Run:
//!
//! `cargo test --release -p plumblog-cli --test cloudflare listing::scale -- --ignored --nocapture`
//!
//! `LISTING_SCALE_N=1700,8500` picks the sizes; `LISTING_0019=<file>` times another version of
//! the migration (e.g. `git show <rev>:migrations/0019_listing.sql`).

use super::plan::statements;
use super::rule::{db_until, migration_sql};
use rusqlite::{Connection, StatementStatus};
use std::time::Instant;

/// `n` published posts, one language each: groups of 3 (en, vi, fr) for 3 posts in 10, the
/// rest alone in `en`; 3 of 50 tags each, every 4th in one of 5 series.
fn seed(conn: &Connection, n: usize) {
    conn.execute_batch(&format!(
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
           VALUES (1, 'a', 'a', 'A', 'owner', 0, 0); \
         WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 50) \
           INSERT INTO tags (id, slug, name) SELECT i, 't' || i, 'T' || i FROM k; \
         WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 5) \
           INSERT INTO series (id, slug, title) SELECT i, 's' || i, 'S' || i FROM k; \
         WITH RECURSIVE k(i) AS (SELECT 10 UNION ALL SELECT i + 1 FROM k WHERE i < {}) \
           INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at, series_id, series_position) \
           SELECT i, 'post', CASE WHEN i % 10 < 3 THEN i - i % 10 ELSE i END, \
           CASE i % 10 WHEN 1 THEN 'vi' WHEN 2 THEN 'fr' ELSE 'en' END, 'p' || i, 'published', \
           i * 1000, 1, 't', 'm', 'h', i, i, CASE WHEN i % 4 = 0 THEN i % 5 + 1 END, i FROM k; \
         INSERT INTO post_tags SELECT id, id % 50 + 1 FROM posts; \
         INSERT OR IGNORE INTO post_tags SELECT id, (id * 7) % 50 + 1 FROM posts; \
         INSERT OR IGNORE INTO post_tags SELECT id, (id * 13) % 50 + 1 FROM posts; \
         INSERT INTO settings (key, value_json, updated_at) \
           VALUES ('site_languages', '[\"en\",\"vi\",\"fr\"]', 0);",
        n + 9
    ))
    .unwrap();
}

/// Runs every statement of `sql` in one transaction: wall ms and VM steps (trigger programs
/// included), and the slowest statement's ms and first words.
fn timed(conn: &Connection, sql: &str) -> (u128, i64, u128, String) {
    conn.execute_batch("BEGIN").unwrap();
    let t = Instant::now();
    let (mut steps, mut worst, mut worst_sql) = (0, 0, String::new());
    for one in statements(sql) {
        let mut st = conn.prepare(&one).unwrap_or_else(|e| panic!("{e}: {one}"));
        let s = Instant::now();
        st.raw_execute().unwrap();
        let ms = s.elapsed().as_millis();
        steps += i64::from(st.get_status(StatementStatus::VmStep));
        if ms >= worst {
            worst = ms;
            worst_sql = st
                .expanded_sql()
                .unwrap_or_default()
                .chars()
                .take(60)
                .collect();
        }
    }
    let ms = t.elapsed().as_millis();
    conn.execute_batch("COMMIT").unwrap();
    (
        ms,
        steps,
        worst,
        worst_sql.split_whitespace().collect::<Vec<_>>().join(" "),
    )
}

const ADD_LANGUAGE: &str = "UPDATE settings SET value_json = '[\"en\",\"vi\",\"fr\",\"de\"]' WHERE key = 'site_languages';";

const PUBLISH: &str = "\
    INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, \
      title, markdown, html, created_at, updated_at) \
      VALUES (900000, 'post', 900000, 'en', 'new', 'published', 1, 1, 't', 'm', 'h', 1, 1); \
    INSERT INTO post_tags (post_id, tag_id) VALUES (900000, 1), (900000, 2), (900000, 3);";

#[test]
#[ignore = "minutes of SQLite; prints numbers, run by hand"]
fn listing_migration_at_size() {
    let sql = std::env::var("LISTING_0019").map_or_else(
        |_| migration_sql("0019_listing.sql"),
        |f| std::fs::read_to_string(f).unwrap(),
    );
    let sizes: Vec<usize> = std::env::var("LISTING_SCALE_N")
        .unwrap_or_else(|_| "1700,8500,15000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    println!(
        "{:>7} {:<14} {:>9} {:>13}  slowest statement",
        "posts", "step", "ms", "VM steps"
    );
    for n in sizes {
        let conn = db_until(Some("0019_listing.sql"));
        seed(&conn, n);
        for (step, run) in [
            ("migrate", sql.as_str()),
            ("re-run", sql.as_str()),
            ("add language", ADD_LANGUAGE),
            ("publish", PUBLISH),
        ] {
            let (ms, steps, worst, what) = timed(&conn, run);
            println!("{n:>7} {step:<14} {ms:>9} {steps:>13}  {worst} ms: {what}");
        }
    }
}
