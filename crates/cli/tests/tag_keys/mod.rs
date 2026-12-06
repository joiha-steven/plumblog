//! `tags.sort_key` sync (`crates/cli/src/tag_keys.rs`) over the fake D1 (real SQLite behind
//! the REST shape), on a database `blog setup` migrated through 0015.
//!
//! The dry run at 10,000 tags prints its batches:
//! `cargo test -p plumblog-cli --test cloudflare tag_keys::dry_run -- --nocapture`

use super::{GOOD, TempDir, client};
use crate::fake_cf::{Failure, Fake};
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, site};
use plumblog_cli::d1::Database;
use plumblog_cli::migrations;
use plumblog_cli::setup::Options as SetupOptions;
use plumblog_cli::tag_keys::{self, BATCH, Counts};
use plumblog_cli::text::Text;
use plumblog_model::sort_key::tag_sort_key;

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
    fake
}

/// `n` tags with no key, as rows from before migration 0015 (or an older Worker) have:
/// Vietnamese, English and numbered names.
fn legacy_tags(fake: &Fake, n: usize) {
    fake.exec(
        DB,
        &format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) \
             INSERT INTO tags (slug, name) SELECT 't' || i, CASE i % 5 \
             WHEN 0 THEN 'Th\u{1ebb} ' || i WHEN 1 THEN '\u{110}\u{e0} L\u{1ea1}t ' || (i % 97) \
             WHEN 2 THEN 'Tag ' || i WHEN 3 THEN '\u{1ea8}m th\u{1ef1}c' ELSE 'Zebra 0' || i END FROM n;"
        ),
    );
}

fn count(fake: &Fake, sql: &str) -> i64 {
    fake.sql(DB, sql)[0]["n"].as_i64().unwrap()
}

/// Every key is the one the Worker would write for the name.
fn all_keyed(fake: &Fake) {
    for row in fake.sql(DB, "SELECT id, name, sort_key FROM tags") {
        let name = row["name"].as_str().unwrap();
        assert_eq!(
            row["sort_key"].as_str(),
            Some(tag_sort_key(name).as_str()),
            "{row:?}"
        );
    }
}

fn c(read: u64, written: u64) -> Counts {
    Counts { read, written }
}

/// One sync, printing each batch; the totals and each batch's counts.
fn sync(fake: &Fake, label: &str) -> (Result<Counts, String>, Vec<Counts>) {
    let mut cl = client(fake, GOOD);
    cl.set_account("acc1").unwrap();
    let db = Database::new(&cl, DB);
    let mut batches = Vec::new();
    let r = tag_keys::sync(&db, |n| {
        batches.push(n);
        println!(
            "{label}: batch {} read {} wrote {}",
            batches.len(),
            n.read,
            n.written
        );
    });
    let r = r.map_err(|e| format!("{e:?}"));
    match &r {
        Ok(t) => println!(
            "{label}: {} batches, read {}, wrote {}",
            batches.len(),
            t.read,
            t.written
        ),
        Err(e) => println!("{label}: stopped after {} batches: {e}", batches.len()),
    }
    (r, batches)
}

fn empty_keys(fake: &Fake) -> i64 {
    count(fake, "SELECT count(*) AS n FROM tags WHERE sort_key = ''")
}

#[test]
fn dry_run_ten_thousand_tags_batched_idempotent_and_resumable() {
    let fake = set_up();
    legacy_tags(&fake, 10_000);
    assert_eq!(empty_keys(&fake), 10_000);

    let (total, batches) = sync(&fake, "first run");
    assert_eq!(total, Ok(c(10_000, 10_000)));
    assert_eq!(batches, vec![c(500, 500); 20]);
    all_keyed(&fake);

    // Steady state: one read per tag, no write request at all.
    let reqs = fake.requests().len();
    let (again, batches) = sync(&fake, "second run");
    assert_eq!(again, Ok(c(10_000, 0)));
    assert_eq!(batches, vec![c(500, 0); 20]);
    assert_eq!(
        fake.requests().len() - reqs,
        21,
        "20 reads and the empty one that ends it"
    );

    // Stale non-empty keys (an older Worker renamed these tags) are fixed too.
    fake.exec(
        DB,
        "UPDATE tags SET sort_key = 'stale' WHERE id IN (7, 4242, 9999)",
    );
    let (fixed, _) = sync(&fake, "three wrong keys");
    assert_eq!(fixed, Ok(c(10_000, 3)));
    all_keyed(&fake);

    // Interrupted: the 4th batch's write (its first id is 1501) fails; 3 batches stay.
    fake.exec(DB, "UPDATE tags SET sort_key = ''");
    fake.fail_body("\"1501\",\"\"]", Failure::Status(400));
    let (stopped, batches) = sync(&fake, "interrupted run");
    assert!(stopped.is_err(), "{stopped:?}");
    assert_eq!(batches, vec![c(500, 500); 3]);
    assert_eq!(empty_keys(&fake), 8_500);
    let (resumed, batches) = sync(&fake, "resumed run");
    assert_eq!(resumed, Ok(c(10_000, 8_500)));
    assert_eq!(batches.iter().map(|b| b.written).sum::<u64>(), 8_500);
    all_keyed(&fake);

    // Six runs and the setup: one socket each at most, never one per request (Windows ran
    // out of ephemeral ports on a socket per request, #383).
    let (requests, connections) = (fake.requests().len(), fake.state().connections);
    println!("{requests} requests over {connections} connections");
    assert!(requests > 100, "{requests}");
    assert!(
        connections <= 12,
        "{connections} connections for {requests} requests"
    );
}

#[test]
fn one_client_reuses_one_connection_for_many_calls() {
    let fake = set_up();
    legacy_tags(&fake, 5_000);
    let before = fake.state().connections;
    let (total, batches) = sync(&fake, "reuse");
    assert_eq!(total, Ok(c(5_000, 5_000)));
    assert_eq!(batches.len(), 10);
    let used = fake.state().connections - before;
    assert_eq!(used, 1, "one run, one connection");
}

#[test]
fn a_key_a_worker_wrote_meanwhile_is_kept() {
    let fake = set_up();
    legacy_tags(&fake, BATCH + 3);
    // A Worker renames tag 2 between this run's read and write, writing the right key for
    // the new name: the compare-and-set on the key read ('') loses, and that is no error.
    let renamed = tag_sort_key("Renamed");
    fake.state().after_query.push((
        "SELECT id, name, sort_key FROM tags".into(),
        format!("UPDATE tags SET name = 'Renamed', sort_key = '{renamed}' WHERE id = 2"),
    ));
    let (total, batches) = sync(&fake, "race");
    assert_eq!(total, Ok(c(BATCH as u64 + 3, BATCH as u64 + 2)));
    assert_eq!(batches, vec![c(BATCH as u64, BATCH as u64 - 1), c(3, 3)]);
    let kept = fake.sql(DB, "SELECT sort_key FROM tags WHERE id = 2");
    assert_eq!(kept[0]["sort_key"].as_str(), Some(renamed.as_str()));
    all_keyed(&fake);
}

#[test]
fn no_tags_is_one_read() {
    let fake = set_up();
    let reqs = fake.requests().len();
    assert_eq!(sync(&fake, "empty").0, Ok(c(0, 0)));
    assert_eq!(fake.requests().len() - reqs, 1);
}
