//! `tags.sort_key` backfill (`crates/cli/src/tag_keys.rs`) over the fake D1 (real SQLite behind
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
use plumblog_cli::tag_keys::{self, BATCH};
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

/// One fill, printing each batch; the rows written per batch.
fn fill(fake: &Fake, label: &str) -> (Result<u64, String>, Vec<u64>) {
    let mut c = client(fake, GOOD);
    c.set_account("acc1").unwrap();
    let db = Database::new(&c, DB);
    let mut batches = Vec::new();
    let r = tag_keys::fill(&db, |n| {
        batches.push(n);
        println!("{label}: batch {} wrote {n}", batches.len());
    });
    let r = r.map_err(|e| format!("{e:?}"));
    println!("{label}: {} batches, total {r:?}", batches.len());
    (r, batches)
}

#[test]
fn dry_run_ten_thousand_tags_batched_idempotent_and_resumable() {
    let fake = set_up();
    legacy_tags(&fake, 10_000);
    assert_eq!(
        count(&fake, "SELECT count(*) AS n FROM tags WHERE sort_key = ''"),
        10_000
    );

    let (total, batches) = fill(&fake, "first run");
    assert_eq!(total, Ok(10_000));
    assert_eq!(batches, vec![500; 20]);
    all_keyed(&fake);

    let reqs = fake.requests().len();
    let (again, batches) = fill(&fake, "second run");
    assert_eq!((again, batches.len()), (Ok(0), 0));
    assert_eq!(
        fake.requests().len() - reqs,
        1,
        "a run with nothing to do is one read"
    );

    // Interrupted: the 4th batch's write (its first id is 1501) fails; 3 batches stay.
    fake.exec(DB, "UPDATE tags SET sort_key = ''");
    fake.fail_body("\"1501\"]", Failure::Status(400));
    let (stopped, batches) = fill(&fake, "interrupted run");
    assert!(stopped.is_err(), "{stopped:?}");
    assert_eq!(batches, vec![500; 3]);
    assert_eq!(
        count(&fake, "SELECT count(*) AS n FROM tags WHERE sort_key = ''"),
        8_500
    );
    let (resumed, batches) = fill(&fake, "resumed run");
    assert_eq!(resumed, Ok(8_500));
    assert_eq!(batches, vec![500; 17]);
    all_keyed(&fake);
}

#[test]
fn a_key_a_newer_worker_wrote_is_kept() {
    let fake = set_up();
    legacy_tags(&fake, BATCH + 3);
    // A newer Worker renames tag 2 while the fill runs: its key must survive the batch that
    // read the row before the rename.
    fake.state().after_query.push((
        "SELECT id, name FROM tags".into(),
        "UPDATE tags SET name = 'Renamed', sort_key = 'newer' WHERE id = 2".into(),
    ));
    let (total, batches) = fill(&fake, "race");
    assert_eq!(total, Ok(BATCH as u64 + 2));
    assert_eq!(batches, vec![BATCH as u64 - 1, 3]);
    let kept = fake.sql(DB, "SELECT sort_key FROM tags WHERE id = 2");
    assert_eq!(kept[0]["sort_key"].as_str(), Some("newer"));
    assert_eq!(
        count(&fake, "SELECT count(*) AS n FROM tags WHERE sort_key = ''"),
        0
    );
}

#[test]
fn no_tags_is_one_read() {
    let fake = set_up();
    let reqs = fake.requests().len();
    assert_eq!(fill(&fake, "empty").0, Ok(0));
    assert_eq!(fake.requests().len() - reqs, 1);
}
