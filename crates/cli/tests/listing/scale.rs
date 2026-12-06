//! Migrations 0019, 0021, 0022 and 0028 at size: wall time, SQLite VM steps and rows written of
//! applying 0019, of re-running it on a migrated database, of adding a site language, of one
//! publish, then of applying 0021 and 0022, then 0028 on that `by_lang` site (it deletes the
//! fallback rows) and its re-run, and flipping multilang off and back on, then off
//! and on again after N edits while off (N = 0, 10, 150 and 1,500: titles, tags, new posts,
//! deleted posts; three frozen languages), on real SQLite without ANALYZE (like D1). Next to
//! each flip, the Worker's budget estimate (`frozen_diff`, `crates/worker/src/api/v1/
//! lang_budget.rs`) in D1 rows: D1 bills an index entry as a row, so it runs above SQLite's
//! `written` (rows changed); `guard read` is the estimate's own read, one per frozen language
//! (of the dirty groups, 0022). `lost set` rows: the same flip after 150 edits with the dirty
//! set emptied, so 0021's full rebuild (the fallback). Last, the cost of one write (publish,
//! edit, tag change, delete) `by_lang` and while off, with and without 0022's capture
//! triggers. Ignored: it takes minutes and its numbers
//! are for reading, not gating (the plans that keep them low are asserted in `plan`; the
//! estimate is held to D1's own numbers in tools/worker-test/multilang-switch.test.mjs). Run:
//!
//! `cargo test --release -p plumblog-cli --test cloudflare listing::scale -- --ignored --nocapture`
//!
//! `LISTING_SCALE_N=1700,8500` picks the sizes; `LISTING_0019=<file>` times another version of
//! the migration (e.g. `git show <rev>:migrations/0019_listing.sql`).

use super::frozen_diff::{
    DIFF_SQL, DIRTY_DIFF_SQL, FALLBACK_SQL, Fallbacks, FrozenDiff, SAVE_ROWS,
};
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

/// Runs every statement of `sql` in one transaction: wall ms, VM steps (trigger programs
/// included), rows written (`total_changes`), and the slowest statement's ms and first words.
fn timed(conn: &Connection, sql: &str) -> (u128, i64, u64, u128, String) {
    let changes = conn.total_changes();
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
        conn.total_changes() - changes,
        worst,
        worst_sql.split_whitespace().collect::<Vec<_>>().join(" "),
    )
}

const ADD_LANGUAGE: &str = "UPDATE settings SET value_json = '[\"en\",\"vi\",\"fr\",\"de\"]' WHERE key = 'site_languages';";

/// The multilang switch (0021) on that site: three languages listed, then the main one only.
const MULTILANG_OFF: &str = "UPDATE settings SET value_json = '\"off\"' WHERE key = 'multilang';";
const MULTILANG_ON: &str =
    "UPDATE settings SET value_json = '\"by_lang\"' WHERE key = 'multilang';";

const PUBLISH: &str = "\
    INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, \
      title, markdown, html, created_at, updated_at) \
      VALUES (900000, 'post', 900000, 'en', 'new', 'published', 1, 1, 't', 'm', 'h', 1, 1); \
    INSERT INTO post_tags (post_id, tag_id) VALUES (900000, 1), (900000, 2), (900000, 3);";

/// `n` edits while off, a quarter each (posts from `from`, ids from `new` for new ones): titles
/// (no listing row moves), tags swapped, new posts in new groups (every third in vi), posts
/// deleted with their tags.
fn edits(n: usize, from: usize, new: usize) -> String {
    let q = n / 4;
    let add = n - 3 * q;
    format!(
        "UPDATE posts SET title = title || '!' WHERE id IN \
           (SELECT id FROM posts WHERE id >= {from} ORDER BY id LIMIT {q}); \
         DELETE FROM post_tags WHERE post_id IN \
           (SELECT id FROM posts WHERE id >= {from} ORDER BY id LIMIT {q} OFFSET {q}); \
         INSERT OR IGNORE INTO post_tags SELECT id, (id * 3) % 50 + 1 FROM posts \
           WHERE id IN (SELECT id FROM posts WHERE id >= {from} ORDER BY id LIMIT {q} OFFSET {q}); \
         WITH RECURSIVE k(i) AS (SELECT {new} UNION ALL SELECT i + 1 FROM k WHERE i < {new} + {add} - 1) \
           INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) \
           SELECT i, 'post', i, CASE WHEN i % 3 = 0 THEN 'vi' ELSE 'en' END, 'n' || i, \
           'published', i * 1000, 1, 't', 'm', 'h', i, i FROM k WHERE {add} > 0; \
         INSERT OR IGNORE INTO post_tags SELECT id, id % 50 + 1 FROM posts \
           WHERE id >= {new} AND id < {new} + {add}; \
         DELETE FROM post_tags WHERE post_id IN \
           (SELECT id FROM posts WHERE id >= {from} ORDER BY id LIMIT {q} OFFSET 2 * {q}); \
         DELETE FROM posts WHERE id IN \
           (SELECT id FROM posts WHERE id >= {from} ORDER BY id LIMIT {q} OFFSET 2 * {q});"
    )
}

/// Languages frozen now: turning off writes the save and a mark for each.
/// The fallback rows turning off will build in en, counted as the Worker's guard counts them
/// (migration 0028), and its estimate: rows written and read.
fn fallback_build(conn: &Connection) -> (i64, i64) {
    let f = conn
        .query_row(FALLBACK_SQL, rusqlite::params!["en", 0], |r| {
            Ok(Fallbacks {
                rows: r.get(0)?,
                in_series: r.get(1)?,
                tag_rows: r.get(2)?,
                tags_indexed: r.get(3)?,
            })
        })
        .unwrap();
    let posts: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM posts WHERE status = 'published' AND kind = 'post'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    (f.build_rows(), f.build_reads(posts))
}

/// What turning on deletes in en, from its counters as the guard reads them (0028): rows
/// written and read; nothing when en's fallbacks are not marked.
fn fallback_purge(conn: &Connection) -> (i64, i64) {
    conn.query_row(
        "SELECT SUM(CASE WHEN kind = 'home' THEN entries END), \
           SUM(CASE WHEN kind = 'home' THEN entries - native ELSE 0 END), \
           SUM(CASE WHEN kind = 'series' THEN entries - native ELSE 0 END), \
           SUM(CASE WHEN kind = 'tag' THEN entries - native ELSE 0 END), \
           SUM(CASE WHEN kind = 'tag' AND native > 0 THEN entries - native ELSE 0 END), \
           'en' IN (SELECT lang FROM listing_fallbacks) \
         FROM listing_counts WHERE lang = 'en'",
        [],
        |r| {
            let f = Fallbacks {
                rows: r.get(1)?,
                in_series: r.get(2)?,
                tag_rows: r.get(3)?,
                tags_indexed: r.get(4)?,
            };
            let marked: bool = r.get(5)?;
            Ok(if marked {
                (f.purge_rows(), f.purge_reads(r.get(0)?))
            } else {
                (0, 0)
            })
        },
    )
    .unwrap()
}

fn frozen(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM listing_frozen", [], |r| r.get(0))
        .unwrap()
}

/// Groups in the dirty set, and whether the frozen languages are tracked (all or none here).
fn dirty(conn: &Connection) -> (i64, bool) {
    conn.query_row(
        "SELECT (SELECT COUNT(*) FROM listing_dirty WHERE grp > 0), \
         EXISTS (SELECT 1 FROM listing_frozen_tracked)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

/// The guard's read for each frozen language, timed like [`timed`]: ms, VM steps, and the
/// estimate of the flip on (D1 rows written and read: the save, then each language's diff),
/// as `lang_budget::estimate` makes it: from the dirty groups when tracked, else whole.
fn guard(conn: &Connection) -> (u128, i64, [i64; 4]) {
    let (groups, tracked) = dirty(conn);
    let langs: Vec<String> = conn
        .prepare("SELECT lang FROM listing_frozen ORDER BY lang")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let posts: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM posts WHERE status = 'published' AND kind = 'post'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    // The main language's rows: what a frozen one will hold, about (the guard's reference).
    let wanted: (i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM listing WHERE lang = 'en'), \
             (SELECT COUNT(*) FROM tag_listing WHERE lang = 'en')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let t = Instant::now();
    // The set's rows and its run row, emptied once nothing is frozen.
    let (mut steps, mut rows, mut reads) = (0, SAVE_ROWS + groups + 1, 0);
    let (mut bound, mut bound_reads) = (SAVE_ROWS + groups + 1, 0);
    for lang in &langs {
        let skip = tracked && groups == 0;
        let mut st = conn
            .prepare(if tracked { DIRTY_DIFF_SQL } else { DIFF_SQL })
            .unwrap();
        let d = if skip {
            FrozenDiff::default()
        } else {
            // The flip it estimates turns multilang on (`by_lang` after the save: ?2 = 1).
            st.query_row(rusqlite::params![lang, 1], |r| {
                let mut c = [0i64; 10];
                for (i, v) in c.iter_mut().enumerate() {
                    *v = r.get(i)?;
                }
                Ok(FrozenDiff::from_columns(c))
            })
            .unwrap()
        };
        steps += i64::from(st.get_status(StatementStatus::VmStep));
        let (stored, tags): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM listing WHERE lang = ?1), \
                 (SELECT COUNT(*) FROM tag_listing WHERE lang = ?1)",
                [lang],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(d.columns().len(), 10);
        if tracked {
            rows += d.rows() + 1;
            reads += d.dirty_reads(groups);
        } else {
            rows += d.rows();
            reads += d.reads(posts, stored, tags);
        }
        bound += FrozenDiff::bound_rows((stored, tags), wanted);
        bound_reads += FrozenDiff::bound_reads(posts, (stored, tags), wanted);
    }
    // Each plus en's fallback rows deleted (0028).
    let (pw, pr) = fallback_purge(conn);
    (
        t.elapsed().as_millis(),
        steps,
        [bound + pw, bound_reads + pr, rows + pw, reads + pr],
    )
}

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
        "{:>7} {:<22} {:>9} {:>13} {:>9} {:>9} {:>9}  slowest statement",
        "posts", "step", "ms", "VM steps", "written", "est rows", "est reads"
    );
    let later: String = [
        "0020_spring_width_px.sql",
        "0021_multilang.sql",
        "0022_multilang_dirty.sql",
    ]
    .map(migration_sql)
    .concat();
    let m22 = migration_sql("0022_multilang_dirty.sql");
    let m28 = migration_sql("0028_listing_no_fallback.sql");
    for n in sizes {
        let conn = db_until(Some("0019_listing.sql"));
        seed(&conn, n);
        for (step, run) in [
            ("migrate", sql.as_str()),
            ("re-run", sql.as_str()),
            ("add language", ADD_LANGUAGE),
            ("publish", PUBLISH),
            ("migrate 0021+0022", later.as_str()),
            ("re-run 0022", m22.as_str()),
            ("migrate 0028", m28.as_str()),
            ("re-run 0028", m28.as_str()),
            ("multilang off", MULTILANG_OFF),
            ("multilang on", MULTILANG_ON),
        ] {
            let fb = (step == "multilang off").then(|| fallback_build(&conn));
            let (ms, steps, written, worst, what) = timed(&conn, run);
            // Off: the save, a mark and run per frozen language, the run's start, en's fallbacks.
            let est = if let Some(fb) = fb {
                format!(
                    "{:>9} {:>9}",
                    SAVE_ROWS + 2 * frozen(&conn) + 1 + fb.0,
                    fb.1
                )
            } else {
                format!("{:>9} {:>9}", "", "")
            };
            println!(
                "{n:>7} {step:<22} {ms:>9} {steps:>13} {written:>9} {est}  {worst} ms: {what}"
            );
        }
        let mut new = 1_000_000;
        for (i, (k, lost)) in [
            (0, false),
            (10, false),
            (150, false),
            (1_500, false),
            (150, true),
        ]
        .into_iter()
        .enumerate()
        {
            let fb = fallback_build(&conn);
            let (ms, steps, written, ..) = timed(&conn, MULTILANG_OFF);
            let est = SAVE_ROWS + 2 * frozen(&conn) + 1 + fb.0;
            println!(
                "{n:>7} {:<22} {ms:>9} {steps:>13} {written:>9} {est:>9}",
                "multilang off"
            );
            conn.execute_batch(&edits(k, 10 + i * (n / 8), new))
                .unwrap();
            new += k;
            if lost {
                conn.execute_batch("DELETE FROM listing_dirty").unwrap();
            }
            let tag = if lost { ", lost set" } else { "" };
            // The guard's bound (what it reserves when that fits, skipping the read), then the
            // diff read it makes when the bound does not fit, and the flip with the diff's
            // estimate.
            let (ms, steps, [bound, bound_reads, rows, reads]) = guard(&conn);
            println!(
                "{n:>7} {:<22} {:>9} {:>13} {:>9} {bound:>9} {bound_reads:>9}",
                format!("bound, {k} edits{tag}"),
                "",
                "",
                ""
            );
            println!(
                "{n:>7} {:<22} {ms:>9} {steps:>13} {:>9} {rows:>9} {reads:>9}",
                format!("guard read, {k} edits{tag}"),
                ""
            );
            let (ms, steps, written, worst, what) = timed(&conn, MULTILANG_ON);
            println!(
                "{n:>7} {:<22} {ms:>9} {steps:>13} {written:>9} {rows:>9} {reads:>9}  {worst} ms: {what}",
                format!("on after {k} edits{tag}")
            );
        }
        writes(&conn, n);
    }
}

/// The capture triggers of 0022, dropped to measure a write without them (0021's cost).
const CAPTURE: [&str; 6] = [
    "listing_dirty_post_insert",
    "listing_dirty_post_delete",
    "listing_dirty_post_update",
    "listing_dirty_tag_insert",
    "listing_dirty_tag_delete",
    "listing_dirty_tag_update",
];

/// One write of each kind on post `id` (a published en post of the fixture, alone in its
/// group, reset first to tags 1 to 3 and no series, so every measured write has the same
/// shape) and a new post `id + 800_000`, as the app makes them: the reset, then the write.
fn one_write(kind: &str, id: i64) -> (String, String) {
    let new = id + 800_000;
    let reset = format!(
        "DELETE FROM post_tags WHERE post_id = {id}; \
         INSERT INTO post_tags (post_id, tag_id) VALUES ({id}, 1), ({id}, 2), ({id}, 3); \
         UPDATE posts SET series_id = NULL, series_position = NULL WHERE id = {id};"
    );
    let write = match kind {
        "publish" => format!(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) \
               VALUES ({new}, 'post', {new}, 'en', 'w{new}', 'published', 1, 1, 't', 'm', 'h', 1, 1); \
             INSERT INTO post_tags (post_id, tag_id) VALUES ({new}, 1), ({new}, 2), ({new}, 3);"
        ),
        "edit" => format!("UPDATE posts SET published_at = published_at + 1 WHERE id = {id};"),
        "tag change" => format!(
            "DELETE FROM post_tags WHERE post_id = {id} AND tag_id = 3; \
             INSERT INTO post_tags (post_id, tag_id) VALUES ({id}, 50);"
        ),
        _ => format!("DELETE FROM posts WHERE id = {id};"),
    };
    (reset, write)
}

/// The extra cost of 0022's capture per write: `by_lang` and off, each with and without the
/// capture triggers (dropped and made again by re-running 0022), VM steps, rows written and
/// rows added to the dirty set.
fn writes(conn: &Connection, n: usize) {
    // 0022 puts the capture triggers back, and its settings bodies; 0028 then its own.
    let restore = ["0022_multilang_dirty.sql", "0028_listing_no_fallback.sql"]
        .map(migration_sql)
        .concat();
    let drop: String = CAPTURE.map(|t| format!("DROP TRIGGER {t};")).concat();
    let mut last = 0i64;
    let mut next = || -> i64 {
        last = conn
            .query_row(
                "SELECT id FROM posts WHERE status = 'published' AND kind = 'post' \
                 AND lang = 'en' AND translation_group = id AND id > ?1 AND id < 800000 \
                 ORDER BY id LIMIT 1",
                [last],
                |r| r.get(0),
            )
            .unwrap();
        last
    };
    let size = |conn: &Connection| -> i64 {
        conn.query_row("SELECT COUNT(*) FROM listing_dirty", [], |r| r.get(0))
            .unwrap()
    };
    for (mode, flip) in [("by_lang", MULTILANG_ON), ("off", MULTILANG_OFF)] {
        timed(conn, flip);
        for (capture, setup) in [("0022", ""), ("no capture", drop.as_str())] {
            if !setup.is_empty() {
                conn.execute_batch(setup).unwrap();
            }
            for kind in ["publish", "edit", "tag change", "delete"] {
                let id = next();
                let (reset, write) = one_write(kind, id);
                conn.execute_batch(&reset).unwrap();
                // The reset put the group in the set while off: out again, so the write pays
                // its first capture, not a repeat's.
                conn.execute_batch(&format!("DELETE FROM listing_dirty WHERE grp = {id}"))
                    .unwrap();
                let set = size(conn);
                let (ms, steps, written, ..) = timed(conn, &write);
                println!(
                    "{n:>7} {:<22} {ms:>9} {steps:>13} {written:>9} {:>9}",
                    format!("{kind}, {mode}, {capture}"),
                    size(conn) - set
                );
            }
            conn.execute_batch(&restore).unwrap();
        }
    }
    // Leave it on: nothing frozen.
    timed(conn, MULTILANG_ON);
}
