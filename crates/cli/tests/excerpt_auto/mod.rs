//! `posts.excerpt_auto` backfill (`crates/cli/src/excerpt_auto.rs`) over the fake D1 (real
//! SQLite behind the REST shape), on a database `blog setup` migrated through 0017.
//!
//! The dry runs at 0, 1,000 and 10,000 posts print their batches and requests:
//! `cargo test -p plumblog-cli --test cloudflare excerpt_auto::dry_run -- --nocapture`

use super::{GOOD, TempDir, client};
use crate::fake_cf::{Failure, Fake};
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, site};
use plumblog_cli::d1::Database;
use plumblog_cli::excerpt_auto::{self, BATCH, Counts};
use plumblog_cli::migrations;
use plumblog_cli::setup::Options as SetupOptions;
use plumblog_cli::text::Text;

const DB: &str = "db-1";

fn set_up() -> Fake {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    setup_ok(&setup_with(
        &fake,
        &dir,
        &SetupOptions::default(),
        &migrations::bundled(),
        &Text::new("en"),
    ));
    fake.exec(
        DB,
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
         VALUES (1, 'u', 'u', 'U', 'owner', 0, 0);",
    );
    fake
}

/// `n` undecided posts, as rows from before migration 0017 have: every third has a written
/// excerpt, the rest the automatic excerpt of their body ("Body i." renders to itself).
fn legacy_posts(fake: &Fake, n: usize) {
    if n == 0 {
        return;
    }
    fake.exec(
        DB,
        &format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) \
             INSERT INTO posts (kind, translation_group, lang, slug, status, author_id, title, \
             markdown, html, excerpt, created_at, updated_at) \
             SELECT 'post', i, 'en', 's' || i, 'draft', 1, 't', 'Body ' || i || '.', 'h', \
             CASE WHEN i % 3 = 0 THEN 'Mine ' || i ELSE 'Body ' || i || '.' END, i, i FROM n;"
        ),
    );
}

fn count(fake: &Fake, sql: &str) -> i64 {
    fake.sql(DB, sql)[0]["n"].as_i64().unwrap()
}

fn undecided(fake: &Fake) -> i64 {
    count(
        fake,
        "SELECT count(*) AS n FROM posts WHERE excerpt_auto IS NULL",
    )
}

/// Every decided row says what its excerpt is: written iff it differs from the body's.
fn all_right(fake: &Fake) {
    for row in fake.sql(DB, "SELECT id, markdown, excerpt, excerpt_auto FROM posts") {
        let auto = excerpt_auto::is_auto(
            row["markdown"].as_str().unwrap(),
            row["excerpt"].as_str().unwrap(),
        );
        assert_eq!(
            row["excerpt_auto"].as_i64(),
            Some(i64::from(auto)),
            "{row:?}"
        );
    }
}

fn c(read: u64, written: u64) -> Counts {
    Counts { read, written }
}

/// One sync, printing each batch; the totals, each batch's counts and the requests it made.
fn sync(fake: &Fake, label: &str) -> (Result<Counts, String>, Vec<Counts>, usize) {
    let mut cl = client(fake, GOOD);
    cl.set_account("acc1").unwrap();
    let db = Database::new(&cl, DB);
    let mut batches = Vec::new();
    let before = fake.requests().len();
    let r = excerpt_auto::sync(&db, |n| {
        batches.push(n);
        println!(
            "{label}: batch {} read {} wrote {}",
            batches.len(),
            n.read,
            n.written
        );
    });
    let reqs = fake.requests().len() - before;
    let r = r.map_err(|e| format!("{e:?}"));
    match &r {
        Ok(t) => println!(
            "{label}: {} batches, {reqs} requests, rows read {}, rows written {}",
            batches.len(),
            t.read,
            t.written
        ),
        Err(e) => println!("{label}: stopped after {} batches: {e}", batches.len()),
    }
    (r, batches, reqs)
}

#[test]
fn dry_run_sizes_and_steady_state() {
    for n in [0usize, 1_000, 10_000] {
        let fake = set_up();
        legacy_posts(&fake, n);
        let label = format!("{n} posts");
        let (total, batches, reqs) = sync(&fake, &format!("{label}, first run"));
        let n64 = n as u64;
        assert_eq!(total, Ok(c(n64, n64)));
        let full = n / BATCH;
        assert_eq!(batches.len(), full);
        // One read and one write per full batch, then the empty read that ends it.
        assert_eq!(reqs, 2 * full + 1);
        assert_eq!(undecided(&fake), 0);
        all_right(&fake);
        let written = count(
            &fake,
            "SELECT count(*) AS n FROM posts WHERE excerpt_auto = 0",
        );
        assert_eq!(written, i64::try_from(n / 3).unwrap());

        // Steady state: one read that finds no row, no write.
        let (again, batches, reqs) = sync(&fake, &format!("{label}, second run"));
        assert_eq!(again, Ok(c(0, 0)));
        assert!(batches.is_empty());
        assert_eq!(reqs, 1);
    }
}

#[test]
fn the_read_walks_the_partial_index_so_steady_state_reads_no_row() {
    let fake = set_up();
    legacy_posts(&fake, 300);
    let plan = fake.sql(
        DB,
        &format!(
            "EXPLAIN QUERY PLAN SELECT id, version, markdown, excerpt FROM posts \
             WHERE excerpt_auto IS NULL AND id > 0 ORDER BY id LIMIT {BATCH}"
        ),
    );
    let detail: Vec<&str> = plan.iter().filter_map(|r| r["detail"].as_str()).collect();
    assert!(
        detail
            .iter()
            .any(|d| d.contains("posts_excerpt_auto_unknown")),
        "{detail:?}"
    );
    assert!(
        !detail.iter().any(|d| d.contains("TEMP B-TREE")),
        "{detail:?}"
    );
}

#[test]
fn interrupted_run_resumes_and_decided_rows_are_not_read_again() {
    let fake = set_up();
    legacy_posts(&fake, 3 * BATCH + 7);
    // The 3rd batch's write fails (its first id is 201, a written excerpt): two batches stay written.
    fake.fail_body("[\"0\",\"201\",", Failure::Status(400));
    let (stopped, batches, _) = sync(&fake, "interrupted run");
    assert!(stopped.is_err(), "{stopped:?}");
    assert_eq!(batches, vec![c(BATCH as u64, BATCH as u64); 2]);
    assert_eq!(undecided(&fake), i64::try_from(BATCH + 7).unwrap());
    let (resumed, _, _) = sync(&fake, "resumed run");
    assert_eq!(resumed, Ok(c(BATCH as u64 + 7, BATCH as u64 + 7)));
    all_right(&fake);
}

#[test]
fn an_edit_a_worker_made_meanwhile_wins() {
    let fake = set_up();
    legacy_posts(&fake, BATCH + 3);
    // Between this run's read and write, a Worker saves post 2 with a written excerpt (its
    // version moves on, the column is set): the compare-and-set loses, and that is no error.
    // Post 5 is edited by an older Worker that does not know the column: its version moves on
    // and the row stays undecided for the next run, never decided from stale content.
    fake.state().after_query.push((
        "SELECT id, version, markdown, excerpt FROM posts".into(),
        "UPDATE posts SET excerpt = 'Worker wrote this', excerpt_auto = 0, \
         version = version + 1 WHERE id = 2; \
         UPDATE posts SET excerpt = 'Old Worker wrote this', version = version + 1 WHERE id = 5;"
            .into(),
    ));
    let (total, batches, _) = sync(&fake, "race");
    let b = BATCH as u64;
    assert_eq!(total, Ok(c(b + 3, b + 1)));
    assert_eq!(batches, vec![c(b, b - 2), c(3, 3)]);
    let kept = fake.sql(DB, "SELECT excerpt, excerpt_auto FROM posts WHERE id = 2");
    assert_eq!(kept[0]["excerpt"].as_str(), Some("Worker wrote this"));
    assert_eq!(kept[0]["excerpt_auto"].as_i64(), Some(0));
    assert_eq!(undecided(&fake), 1, "post 5, left for the next run");
    let (next, _, _) = sync(&fake, "next run");
    assert_eq!(next, Ok(c(1, 1)));
    all_right(&fake);
}

#[test]
fn version_is_not_bumped() {
    let fake = set_up();
    legacy_posts(&fake, 5);
    assert_eq!(sync(&fake, "five").0, Ok(c(5, 5)));
    assert_eq!(
        count(&fake, "SELECT count(*) AS n FROM posts WHERE version <> 1"),
        0
    );
}
