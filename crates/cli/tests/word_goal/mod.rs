//! Migration 0023 (`posts.word_goal`) on real SQLite without ANALYZE (like D1): the plans of
//! the Worker's statements that name the column, that setting only the goal writes one row and
//! no trigger, and (ignored, for reading) its cost at 1.7k, 8.5k and 15k posts:
//!
//! `cargo test --release -p plumblog-cli --test cloudflare word_goal::scale -- --ignored --nocapture`

use plumblog_cli::migrations;
use rusqlite::{Connection, StatementStatus};
use std::time::Instant;

const MIGRATION: &str = "0023_post_word_goal.sql";

/// The Worker's goal-only write (`crates/worker/src/d1/posts.rs`, `set_word_goal`).
const SET_GOAL: &str = "UPDATE posts SET word_goal = 500, version = version + 1 \
     WHERE id = 20 AND version = 1 AND status <> 'trashed'";
/// The Worker's post read (`POST_COLS` by id), the shape every editor open takes.
const READ_POST: &str = "SELECT p.id, p.series_position, p.word_goal, p.version, \
     (SELECT group_concat(tag_id) FROM post_tags WHERE post_id = p.id) FROM posts p WHERE p.id = 20";

/// A database with every bundled migration before `stop` (all of them with `None`).
fn db_until(stop: Option<&str>) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    for m in migrations::bundled() {
        if Some(m.name.as_str()) == stop {
            break;
        }
        conn.execute_batch(&m.sql)
            .unwrap_or_else(|e| panic!("{}: {e}", m.name));
    }
    conn
}

fn migration() -> String {
    migrations::bundled()
        .into_iter()
        .find(|m| m.name == MIGRATION)
        .unwrap()
        .sql
}

/// `n` published posts (as `listing::scale`): one author, 3 of 50 tags each, every 4th in a series.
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
           SELECT i, 'post', i, 'en', 'p' || i, 'published', i * 1000, 1, 't', 'm', 'h', i, i, \
           CASE WHEN i % 4 = 0 THEN i % 5 + 1 END, i FROM k; \
         INSERT INTO post_tags (post_id, tag_id) SELECT id, id % 50 + 1 FROM posts; \
         INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, (id * 7) % 50 + 1 FROM posts;",
        n + 9
    ))
    .unwrap();
}

/// Runs `sql` (one statement): wall microseconds, VM steps (trigger programs included), rows written.
fn timed(conn: &Connection, sql: &str) -> (u128, i64, u64) {
    let changes = conn.total_changes();
    let mut st = conn.prepare(sql).unwrap_or_else(|e| panic!("{e}: {sql}"));
    let t = Instant::now();
    st.raw_execute().unwrap();
    let us = t.elapsed().as_micros();
    let steps = i64::from(st.get_status(StatementStatus::VmStep));
    (us, steps, conn.total_changes() - changes)
}

fn plan(conn: &Connection, sql: &str) -> String {
    let mut st = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    st.query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn plans_search_by_primary_key() {
    let conn = db_until(None);
    seed(&conn, 200);
    assert_eq!(
        plan(&conn, SET_GOAL),
        "SEARCH posts USING INTEGER PRIMARY KEY (rowid=?)"
    );
    let read = plan(&conn, READ_POST);
    assert!(
        read.starts_with("SEARCH p USING INTEGER PRIMARY KEY (rowid=?)"),
        "{read}"
    );
    assert!(read.contains("SEARCH post_tags USING"), "{read}");
}

#[test]
fn a_goal_alone_writes_one_row_and_no_trigger() {
    let conn = db_until(None);
    seed(&conn, 200);
    let before: (i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM listing), (SELECT updated_at FROM posts WHERE id = 20)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let (_, _, written) = timed(&conn, SET_GOAL);
    assert_eq!(written, 1, "only the post's row");
    let after: (i64, i64, Option<i64>) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM listing), (SELECT updated_at FROM posts WHERE id = 20), \
             (SELECT word_goal FROM posts WHERE id = 20)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(after, (before.0, before.1, Some(500)));
}

#[test]
fn rerun_fails_before_writing() {
    let conn = db_until(None);
    seed(&conn, 50);
    let changes = conn.total_changes();
    let err = conn.execute_batch(&migration()).unwrap_err().to_string();
    assert!(err.contains("duplicate column name: word_goal"), "{err}");
    assert_eq!(conn.total_changes(), changes);
}

/// Prints a table: applying 0023, running it again, one publish before and after it, and the
/// goal-only write, at three sizes. The cost must not grow with the posts.
#[test]
#[ignore = "minutes of seeding; numbers for reading"]
fn scale() {
    println!("| Posts | Migration | Re-run | One publish before / after | Goal only |");
    println!("|---|---|---|---|---|");
    for n in [1_700, 8_500, 15_000] {
        let conn = db_until(Some(MIGRATION));
        seed(&conn, n);
        let publish = |id: usize, goal: &str| {
            format!(
                "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
                 author_id, title, markdown, html, created_at, updated_at{}) VALUES ({id}, 'post', \
                 {id}, 'en', 'new{id}', 'published', 1, 1, 't', 'm', 'h', 1, 1{})",
                if goal.is_empty() { "" } else { ", word_goal" },
                goal
            )
        };
        let before = timed(&conn, &publish(900_000, ""));
        let t = Instant::now();
        let changes = conn.total_changes();
        conn.execute_batch(&migration()).unwrap();
        let (mig_ms, mig_rows) = (t.elapsed().as_millis(), conn.total_changes() - changes);
        let t = Instant::now();
        let rerun = conn.execute_batch(&migration()).is_err();
        let rerun_ms = t.elapsed().as_millis();
        let after = timed(&conn, &publish(900_001, ", 1000"));
        let goal = timed(&conn, SET_GOAL);
        println!(
            "| {n} | {mig_ms} ms, {mig_rows} rows | {} in {rerun_ms} ms, 0 rows | {} / {} steps, {} / {} rows | {} steps, {} row, {} us |",
            if rerun { "refused" } else { "RAN" },
            before.1,
            after.1,
            before.2,
            after.2,
            goal.1,
            goal.2,
            goal.0
        );
    }
}
