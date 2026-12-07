//! The drill on a copy of a real backup (skill `migration-drill`, step 4), not run by default:
//! `RERENDER_DRILL_SQL=<backup.sql> RERENDER_DRILL_OUT=<dir> cargo test -p plumblog-cli --test
//! cloudflare rerender::drill -- --ignored --nocapture`. Loads the dump into the fake D1,
//! dry-runs, runs, runs again, checks only `posts` and the search index changed, writes the
//! first code post's HTML before and after to the out dir, then times copies of the posts at
//! 1.7k, 8.5k and 15k posts, every one stale.

use super::{DB, run_within};
use crate::fake_cf::Fake;
use crate::setup::{ALL, site};
use plumblog_cli::rerender::{Counts, day_budget};
use plumblog_model::plan::Plan;
use rusqlite::Connection;
use std::time::Instant;

fn load(fake: &Fake, dump: &str) {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(dump).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    fake.state().sqlite.insert(DB.to_owned(), conn);
}

/// Each table's rows as text, FTS shadow tables left out (the index is checked by `posts_fts`).
fn tables(fake: &Fake) -> Vec<(String, String)> {
    let names = fake.sql(
        DB,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'posts_fts_%' \
         AND name NOT LIKE 'sqlite_%' ORDER BY name",
    );
    names
        .iter()
        .map(|n| {
            let t = n["name"].as_str().unwrap().to_owned();
            let mut rows: Vec<String> = fake
                .sql(DB, &format!("SELECT * FROM \"{t}\""))
                .iter()
                .map(|r| format!("{r:?}"))
                .collect();
            rows.sort();
            (t, rows.join("\n"))
        })
        .collect()
}

fn timed(fake: &Fake, dry_run: bool, label: &str) -> Counts {
    let start = Instant::now();
    let (c, requests) = run_within(fake, dry_run, day_budget(Plan::Free));
    println!(
        "{label}: {:.2} s, {requests} requests, read {}, changed {}, written {}, search {}, \
         rows {}, media left {:?}, stopped {}",
        start.elapsed().as_secs_f64(),
        c.read,
        c.changed,
        c.written,
        c.search_written,
        c.rows,
        c.media_changed,
        c.stopped
    );
    c
}

/// Copies of every post until there are `n`, each stale (an old comment in its HTML, an old
/// search row), so every one is written: the worst case.
fn grow(fake: &Fake, n: i64) {
    let have = fake.sql(DB, "SELECT count(*) AS n, max(id) AS m FROM posts")[0].clone();
    let (have, max) = (have["n"].as_i64().unwrap(), have["m"].as_i64().unwrap());
    let cols: Vec<String> = fake
        .sql(DB, "SELECT name FROM pragma_table_info('posts')")
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_owned())
        .collect();
    let pick = |c: &str, k: i64| match c {
        "id" | "translation_group" => format!("id + {}", k * max),
        "slug" => format!("slug || '-{k}'"),
        "series_id" | "series_position" | "client_id" => "NULL".to_owned(),
        _ => c.to_owned(),
    };
    let mut k = 1;
    while have * k < n {
        let sel: Vec<String> = cols.iter().map(|c| pick(c, k)).collect();
        let left = n - have * k;
        fake.exec(
            DB,
            &format!(
                "INSERT INTO posts ({}) SELECT {} FROM posts WHERE id <= {max} ORDER BY id \
                 LIMIT {left}; INSERT INTO posts_fts (rowid, title, body) SELECT id, title, \
                 'old' FROM posts WHERE id > {} AND id <= {};",
                cols.join(", "),
                sel.join(", "),
                k * max,
                (k + 1) * max
            ),
        );
        k += 1;
    }
    fake.exec(
        DB,
        "UPDATE posts SET html = html || '<!-- old -->'; UPDATE posts_fts SET body = 'old';",
    );
}

#[test]
#[ignore = "needs RERENDER_DRILL_SQL, a backup file"]
fn drill() {
    let path = std::env::var("RERENDER_DRILL_SQL").expect("RERENDER_DRILL_SQL");
    let out = std::env::var("RERENDER_DRILL_OUT").expect("RERENDER_DRILL_OUT");
    let dump = std::fs::read_to_string(path).unwrap();
    let fake = Fake::start(site(ALL));
    load(&fake, &dump);
    let html_before = fake.sql(DB, "SELECT id, html FROM posts");
    let before = tables(&fake);
    timed(&fake, true, "backup copy, dry run");
    assert_eq!(tables(&fake), before, "a dry run wrote");
    timed(&fake, false, "backup copy, run");
    let after = tables(&fake);
    let changed: Vec<&str> = before
        .iter()
        .zip(&after)
        .filter(|(b, a)| b != a)
        .map(|(b, _)| b.0.as_str())
        .collect();
    println!("tables changed: {changed:?}");
    assert!(
        changed.iter().all(|t| ["posts", "posts_fts"].contains(t)),
        "{changed:?}"
    );
    let again = timed(&fake, false, "backup copy, second run");
    assert_eq!(again.written, 0);
    // The first post with a numbered code block (three lines or more) once re-rendered.
    let code = fake.sql(
        DB,
        "SELECT id, html FROM posts WHERE instr(html, 'class=\"ln\"') > 0 ORDER BY id LIMIT 1",
    );
    if let Some(c) = code.first() {
        let id = c["id"].as_i64();
        let old = html_before.iter().find(|r| r["id"].as_i64() == id).unwrap();
        let id = id.unwrap();
        std::fs::write(
            format!("{out}/post-{id}-before.html"),
            old["html"].as_str().unwrap(),
        )
        .unwrap();
        std::fs::write(
            format!("{out}/post-{id}-after.html"),
            c["html"].as_str().unwrap(),
        )
        .unwrap();
        println!("code post {id}: before and after in {out}");
    }
    for n in [1_700, 8_500, 15_000] {
        let fake = Fake::start(site(ALL));
        load(&fake, &dump);
        grow(&fake, n);
        let label = format!("{n} posts");
        timed(&fake, true, &format!("{label}, dry run"));
        let mut day = 1;
        while timed(&fake, false, &format!("{label}, run on day {day}")).stopped {
            day += 1;
        }
        let again = timed(&fake, false, &format!("{label}, steady state"));
        assert_eq!(again.written, 0);
    }
}
