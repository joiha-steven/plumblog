//! Tag and series counter heal (`crates/cli/src/taxon_counts.rs`) over the fake D1 (real
//! SQLite behind the REST shape, with migration 0016's triggers), on a database `blog setup`
//! migrated through 0016.
//!
//! The dry run at 10,000 tags and 10,000 series prints its numbers:
//! `cargo test -p plumblog-cli --test cloudflare taxon_counts::dry_run -- --nocapture`

use super::{GOOD, TempDir, client};
use crate::fake_cf::{Failure, Fake};
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, site};
use plumblog_cli::d1::Database;
use plumblog_cli::migrations;
use plumblog_cli::setup::Options as SetupOptions;
use plumblog_cli::taxon_counts::{self, BATCH, Counts, Kind};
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
    fake
}

/// `tags` tags and `series` series, and `posts` posts alternating `vi` and `en` (every 10th a
/// draft, every 25th a page), each in a series and with up to three tags. The triggers count
/// them as they are inserted.
fn site_of(fake: &Fake, tags: usize, series: usize, posts: usize) {
    fake.exec(
        DB,
        &format!(
            "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
               VALUES (900, 'heal', 'heal', 'Heal', 'writer', 0, 0); \
             WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < {tags}) \
               INSERT INTO tags (id, slug, name) SELECT i, 't' || i, 'T' || i FROM k; \
             WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < {series}) \
               INSERT INTO series (id, slug, title) SELECT i, 's' || i, 'S' || i FROM k; \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {posts}) \
               INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at, series_id) \
               SELECT i, CASE WHEN i % 25 = 0 THEN 'page' ELSE 'post' END, i, \
               CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, 'p' || i, \
               CASE WHEN i % 10 = 0 THEN 'draft' ELSE 'published' END, i, 900, 't', 'm', 'h', \
               i, i, i % {series} + 1 FROM n; \
             INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, id % {tags} + 1 FROM posts; \
             INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, (id * 7) % {tags} + 1 FROM posts; \
             INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, (id * 13) % {tags} + 1 FROM posts;"
        ),
    );
}

fn count(fake: &Fake, sql: &str) -> i64 {
    fake.sql(DB, sql)[0]["n"].as_i64().unwrap()
}

/// The recount of listed posts per (tag or series, language), as `kind id lang posts`.
const RECOUNT: &str = "\
    SELECT 't', pt.tag_id, p.lang, COUNT(*) FROM post_tags pt JOIN posts p ON p.id = pt.post_id \
      WHERE p.status = 'published' AND p.kind = 'post' GROUP BY pt.tag_id, p.lang \
    UNION ALL SELECT 's', p.series_id, p.lang, COUNT(*) FROM posts p \
      WHERE p.series_id IS NOT NULL AND p.status = 'published' AND p.kind = 'post' \
      GROUP BY p.series_id, p.lang";
const STORED: &str = "\
    SELECT 't', tag_id, lang, posts FROM tag_counts WHERE posts <> 0 \
    UNION ALL SELECT 's', series_id, lang, posts FROM series_counts WHERE posts <> 0";

/// Rows where the counters and the recount differ, either way: 0 when they agree.
fn drift(fake: &Fake) -> i64 {
    count(
        fake,
        &format!(
            "SELECT COUNT(*) AS n FROM ( \
             SELECT * FROM (SELECT * FROM ({STORED}) EXCEPT SELECT * FROM ({RECOUNT})) \
             UNION ALL \
             SELECT * FROM (SELECT * FROM ({RECOUNT}) EXCEPT SELECT * FROM ({STORED})))"
        ),
    )
}

fn recount_rows(fake: &Fake) -> i64 {
    count(fake, &format!("SELECT COUNT(*) AS n FROM ({RECOUNT})"))
}

/// Counters wiped, plus a wrong count and a stale row in a language with no post.
fn break_counters(fake: &Fake) {
    fake.exec(
        DB,
        "DELETE FROM tag_counts WHERE tag_id <> 3; DELETE FROM series_counts WHERE series_id <> 3; \
         UPDATE tag_counts SET posts = 99 WHERE tag_id = 3; \
         UPDATE series_counts SET posts = 99 WHERE series_id = 3; \
         INSERT INTO tag_counts VALUES (4, 'fr', 5); INSERT INTO series_counts VALUES (4, 'fr', 5);",
    );
}

fn c(checked: u64, written: u64) -> Counts {
    Counts { checked, written }
}

/// One heal, printing each batch; the totals, each batch, and the requests it sent.
fn sync(fake: &Fake, label: &str) -> (Result<Counts, String>, Vec<(Kind, Counts)>, usize) {
    let mut cl = client(fake, GOOD);
    cl.set_account("acc1").unwrap();
    let db = Database::new(&cl, DB);
    let before = fake.requests().len();
    let mut batches = Vec::new();
    let r = taxon_counts::sync(&db, |k, n| {
        batches.push((k, n));
        println!(
            "{label}: {k:?} batch {} checked {} wrote {}",
            batches.len(),
            n.checked,
            n.written
        );
    });
    let reqs = fake.requests().len() - before;
    let r = r.map_err(|e| format!("{e:?}"));
    match &r {
        Ok(t) => println!(
            "{label}: {reqs} requests, {} batches, checked {}, wrote {}",
            batches.len(),
            t.checked,
            t.written
        ),
        Err(e) => println!("{label}: stopped after {} batches: {e}", batches.len()),
    }
    (r, batches, reqs)
}

#[test]
fn dry_run_ten_thousand_tags_and_series_batched_idempotent_and_resumable() {
    let fake = set_up();
    site_of(&fake, 10_000, 10_000, 20_000);
    assert_eq!(drift(&fake), 0, "the triggers counted every insert");
    let rows = recount_rows(&fake);
    println!("{rows} (taxon, language) pairs with listed posts");

    break_counters(&fake);
    assert!(drift(&fake) > 0);
    let (total, batches, reqs) = sync(&fake, "first run");
    // Every recount row written, but the one kept right (tag 3 and series 3 were set to 99,
    // so they are written too), plus the two stale `fr` rows zeroed.
    let written = total.as_ref().unwrap().written;
    assert_eq!(total, Ok(c(20_000, written)));
    assert_eq!(written, u64::try_from(rows).unwrap() + 2);
    assert_eq!(batches.len(), 40);
    assert_eq!(
        reqs,
        1 + (21 + 20) * 2,
        "trigger check; per kind 20 reads, the empty one, and 20 writes"
    );
    assert_eq!(drift(&fake), 0);

    // Steady state: reads only, no write request at all.
    let (again, batches, reqs) = sync(&fake, "second run");
    assert_eq!(again, Ok(c(20_000, 0)));
    assert!(batches.iter().all(|(_, b)| b.written == 0));
    assert_eq!(reqs, 43);

    // Interrupted: the 4th tag batch (after id 1500) fails; 3 batches stay healed.
    break_counters(&fake);
    fake.fail_body(
        "\"params\":[\"1500\",\"1500\",\"1500\"]",
        Failure::Status(400),
    );
    let (stopped, batches, _) = sync(&fake, "interrupted run");
    assert!(stopped.is_err(), "{stopped:?}");
    assert_eq!(batches.len(), 3);
    let healed = count(
        &fake,
        "SELECT COUNT(*) AS n FROM tag_counts WHERE tag_id <= 1500 AND posts > 0",
    );
    assert_eq!(
        healed,
        count(
            &fake,
            "SELECT COUNT(DISTINCT pt.tag_id || p.lang) AS n FROM post_tags pt JOIN posts p \
         ON p.id = pt.post_id WHERE pt.tag_id <= 1500 AND p.status = 'published' \
         AND p.kind = 'post'",
        )
    );
    assert_eq!(
        count(
            &fake,
            "SELECT COUNT(*) AS n FROM tag_counts WHERE tag_id > 1500 AND tag_id <> 4"
        ),
        0,
        "nothing past the failed batch"
    );
    let (resumed, _, _) = sync(&fake, "resumed run");
    assert!(resumed.is_ok(), "{resumed:?}");
    assert_eq!(drift(&fake), 0);
}

#[test]
fn a_worker_write_meanwhile_is_kept() {
    let fake = set_up();
    site_of(&fake, BATCH + 30, 40, 2_000);
    fake.exec(DB, "DELETE FROM tag_counts; DELETE FROM series_counts;");
    // Between the first tag batch's read and its write, a Worker publishes a new post tagged
    // with a tag of that batch (2) and one of the next (BATCH + 7), in series 5; between the
    // first and second batch it trashes post 4 (tags 5, 29, 53, series 5, `vi`). The
    // triggers count both, and the heal's single-statement recounts include them.
    let post = |id: i64| {
        format!(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at, series_id) \
           VALUES ({id}, 'post', {id}, 'vi', 'n{id}', 'published', 1, 900, 't', 'm', 'h', 1, 1, 5);"
        )
    };
    fake.state().after_query.push((
        "\"params\":[\"0\",\"0\",\"0\"],\"sql\":\"WITH k(id) AS (SELECT id FROM tags".into(),
        format!(
            "{} INSERT INTO post_tags (post_id, tag_id) VALUES (9001, 2), (9001, {});",
            post(9001),
            BATCH + 7
        ),
    ));
    fake.state().after_query.push((
        "INSERT INTO tag_counts".into(),
        "UPDATE posts SET trashed_from = status, status = 'trashed' WHERE id = 4;".into(),
    ));
    let before = |t: i64| {
        count(
            &fake,
            &format!(
                "SELECT COUNT(*) AS n FROM post_tags pt JOIN posts p ON p.id = pt.post_id \
                 WHERE pt.tag_id = {t} AND p.lang = 'vi' AND p.status = 'published' \
                 AND p.kind = 'post'"
            ),
        )
    };
    let (two, late) = (before(2), before(i64::try_from(BATCH).unwrap() + 7));
    let (total, batches, _) = sync(&fake, "race");
    assert!(total.is_ok(), "{total:?}");
    assert_eq!(batches[0].1.checked, BATCH as u64);
    assert!(
        fake.state().after_query.is_empty(),
        "both Worker writes ran"
    );
    assert_eq!(
        drift(&fake),
        0,
        "the Worker's write is counted, nothing lost or doubled"
    );
    let stored = |t: usize| {
        count(
            &fake,
            &format!("SELECT posts AS n FROM tag_counts WHERE tag_id = {t} AND lang = 'vi'"),
        )
    };
    assert_eq!(stored(2), two + 1);
    assert_eq!(stored(BATCH + 7), late + 1);
}

#[test]
fn missing_triggers_stop_the_heal_with_their_names() {
    let fake = set_up();
    site_of(&fake, 10, 5, 50);
    fake.exec(
        DB,
        "DROP TRIGGER posts_count_delete; DROP TRIGGER post_tags_count_insert; \
         DELETE FROM tag_counts;",
    );
    let (r, batches, reqs) = sync(&fake, "no triggers");
    let Err(e) = r else { panic!("{r:?}") };
    assert!(
        e.contains("MissingTriggers([\"post_tags_count_insert\", \"posts_count_delete\"])"),
        "{e}"
    );
    assert!(batches.is_empty());
    assert_eq!(reqs, 1, "the check alone, nothing written");
    assert_eq!(count(&fake, "SELECT COUNT(*) AS n FROM tag_counts"), 0);
}

#[test]
fn no_tags_or_series_is_three_requests() {
    let fake = set_up();
    let (r, _, reqs) = sync(&fake, "empty");
    assert_eq!(r, Ok(c(0, 0)));
    assert_eq!(reqs, 3);
}
