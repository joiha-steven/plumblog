//! Migration 0019's reader listings: the triggers against the rule (`rule`), and the heal
//! (`crates/cli/src/listing.rs`) over the fake D1 (real SQLite behind the REST shape), on a
//! database `blog setup` migrated through 0019.
//!
//! The dry run prints its numbers:
//! `cargo test -p plumblog-cli --test cloudflare listing::heal -- --nocapture`

mod cost;
mod fallback;
// The Worker's budget estimate of turning multilang on (pure SQL and arithmetic; the worker
// crate is wasm-only, so its file is compiled here too): planned in `plan`, printed in `scale`.
#[path = "../../../worker/src/d1/frozen_diff.rs"]
mod frozen_diff;
mod plan;
mod rule;
mod scale;

use super::{GOOD, TempDir, client};
use crate::fake_cf::{Failure, Fake};
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, site};
use plumblog_cli::d1::Database;
use plumblog_cli::listing::{self, BATCH, Counts};
use plumblog_cli::migrations;
use plumblog_cli::setup::Options as SetupOptions;
use plumblog_cli::text::Text;

const DB: &str = "db-1";

fn langs() -> Vec<String> {
    ["en", "vi", "fr"].map(str::to_owned).to_vec()
}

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
        "INSERT INTO settings (key, value_json, updated_at) \
         VALUES ('site_languages', '[\"en\",\"vi\",\"fr\"]', 0) \
         ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json; \
         INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '\"by_lang\"', 0) \
         ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;",
    );
    fake
}

/// `posts` posts in groups of two (`en`, then `vi`; every 10th a draft, every 25th a page),
/// 50 tags, 3 per post, every 3rd post in one of 5 series. The triggers build the listings as
/// they are inserted.
pub fn site_of(exec: impl Fn(&str), posts: usize) {
    exec(&format!(
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
           VALUES (900, 'heal', 'heal', 'Heal', 'writer', 0, 0); \
         WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 50) \
           INSERT INTO tags (id, slug, name) SELECT i, 't' || i, 'T' || i FROM k; \
         WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 5) \
           INSERT INTO series (id, slug, title) SELECT i, 's' || i, 'S' || i FROM k; \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {posts}) \
           INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at, series_id, series_position) \
           SELECT i, CASE WHEN i % 25 = 0 THEN 'page' ELSE 'post' END, (i + 1) / 2, \
           CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, 'p' || i, \
           CASE WHEN i % 10 = 0 THEN 'draft' ELSE 'published' END, i, 900, 't', 'm', 'h', \
           i, i, CASE WHEN i % 3 = 0 THEN i % 5 + 1 END, i FROM n; \
         INSERT OR IGNORE INTO post_tags SELECT id, id % 50 + 1 FROM posts; \
         INSERT OR IGNORE INTO post_tags SELECT id, (id * 7) % 50 + 1 FROM posts; \
         INSERT OR IGNORE INTO post_tags SELECT id, (id * 13) % 50 + 1 FROM posts;"
    ));
}

fn drift(fake: &Fake) -> Vec<String> {
    let st = fake.state();
    rule::drift(st.sqlite.get(DB).unwrap(), &langs())
}

fn count(fake: &Fake, sql: &str) -> i64 {
    fake.sql(DB, sql)[0]["n"].as_i64().unwrap()
}

/// Drift the triggers keep consistent among themselves but wrong against the posts: wrong
/// counters, missing tag rows, wrong dates, missing rows, and a row of a group with no post.
fn break_listing(fake: &Fake) {
    fake.exec(
        DB,
        "UPDATE listing_counts SET entries = 99 WHERE key_id = 3; \
         DELETE FROM tag_listing WHERE tag_id = 4; \
         UPDATE listing SET published_at = 0 WHERE grp % 7 = 0; \
         DELETE FROM listing WHERE grp % 5 = 0; \
         INSERT INTO listing VALUES (999999, 'en', 1, 0, 1, 900, NULL, NULL, 1);",
    );
}

fn c(checked: u64, written: u64) -> Counts {
    Counts { checked, written }
}

/// One heal; the totals, each batch, and the requests it sent.
fn sync(fake: &Fake, label: &str) -> (Result<Counts, String>, Vec<Counts>, usize) {
    let mut cl = client(fake, GOOD);
    cl.set_account("acc1").unwrap();
    let db = Database::new(&cl, DB);
    let before = fake.requests().len();
    let mut batches = Vec::new();
    let r = listing::sync(&db, true, true, |n| batches.push(n));
    let reqs = fake.requests().len() - before;
    let r = r.map_err(|e| format!("{e:?}"));
    println!("{label}: {reqs} requests, {} batches, {r:?}", batches.len());
    (r, batches, reqs)
}

#[test]
fn heal_fixes_drift_is_silent_after_and_resumes() {
    let fake = set_up();
    site_of(|s| fake.exec(DB, s), 2_000);
    assert_eq!(drift(&fake), Vec::<String>::new(), "the triggers built it");
    let groups = count(
        &fake,
        "SELECT COUNT(DISTINCT translation_group) AS n FROM posts",
    );
    assert_eq!(groups, 1_000);

    break_listing(&fake);
    assert!(!drift(&fake).is_empty());
    let (total, batches, reqs) = sync(&fake, "first run");
    let total = total.unwrap();
    assert_eq!(total.checked, 1_001, "every group and the stale one");
    assert!(total.written > 0);
    assert_eq!(batches.len(), 3);
    assert_eq!(
        reqs,
        1 + 3 * 2 + 2,
        "trigger check, read and heal per batch, counters read and heal"
    );
    assert_eq!(drift(&fake), Vec::<String>::new());

    // Steady state: nothing written.
    let (again, _, reqs) = sync(&fake, "second run");
    assert_eq!(again, Ok(c(1_001 - 1, 0)), "the stale group is gone");
    assert_eq!(
        reqs,
        1 + 3 + 1,
        "reads only: two full batches, one of none, counters"
    );

    // Interrupted: the second batch's heal fails; the first stays healed, the next run ends it.
    break_listing(&fake);
    fake.fail_body(
        "DELETE FROM listing WHERE grp > 500 AND",
        Failure::Status(400),
    );
    let (stopped, batches, _) = sync(&fake, "interrupted run");
    assert!(stopped.is_err(), "{stopped:?}");
    assert_eq!(batches.len(), 1);
    assert_eq!(
        count(
            &fake,
            "SELECT COUNT(*) AS n FROM listing WHERE grp <= 500 AND published_at = 0"
        ),
        0,
        "the first batch is healed"
    );
    assert!(
        count(
            &fake,
            "SELECT COUNT(*) AS n FROM listing WHERE grp > 500 AND published_at = 0"
        ) > 0,
        "nothing past the failed batch"
    );
    let (resumed, _, _) = sync(&fake, "resumed run");
    assert!(resumed.is_ok(), "{resumed:?}");
    assert_eq!(drift(&fake), Vec::<String>::new());
}

#[test]
fn a_worker_write_meanwhile_is_kept() {
    let fake = set_up();
    site_of(|s| fake.exec(DB, s), BATCH * 2 + 60);
    break_listing(&fake);
    // After the first batch's read, before its heal: a Worker publishes a `fr` translation of
    // group 3 with two tags. After that heal: it trashes post 1 (group 1's `en` post).
    fake.state().after_query.push((
        "WITH k(g) AS (SELECT g FROM ( SELECT translation_group AS g FROM posts \
         WHERE translation_group > 0 "
            .into(),
        "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
         author_id, title, markdown, html, created_at, updated_at) VALUES (9001, 'post', 3, \
         'fr', 'n', 'published', 1, 900, 't', 'm', 'h', 1, 1); \
         INSERT INTO post_tags VALUES (9001, 2), (9001, 9);"
            .into(),
    ));
    fake.state().after_query.push((
        "DELETE FROM listing WHERE grp > 0 AND".into(),
        "UPDATE posts SET trashed_from = status, status = 'trashed' WHERE id = 1;".into(),
    ));
    let (total, _, _) = sync(&fake, "race");
    assert!(total.is_ok(), "{total:?}");
    assert!(
        fake.state().after_query.is_empty(),
        "both Worker writes ran"
    );
    assert_eq!(
        drift(&fake),
        Vec::<String>::new(),
        "nothing lost or doubled"
    );
    assert_eq!(
        count(
            &fake,
            "SELECT post_id AS n FROM listing WHERE grp = 3 AND lang = 'fr'"
        ),
        9001
    );
}

#[test]
fn missing_triggers_stop_the_heal_with_their_names() {
    let fake = set_up();
    site_of(|s| fake.exec(DB, s), 50);
    fake.exec(
        DB,
        "DROP TRIGGER listing_langs_update; DROP TRIGGER listing_tag_insert; \
         DROP TRIGGER listing_dirty_tag_delete; DELETE FROM listing_counts;",
    );
    let (r, batches, reqs) = sync(&fake, "no triggers");
    let Err(e) = r else { panic!("{r:?}") };
    assert!(
        e.contains(
            "MissingTriggers([\"listing_tag_insert\", \"listing_langs_update\", \
             \"listing_dirty_tag_delete\"])"
        ),
        "{e}"
    );
    assert!(batches.is_empty());
    assert_eq!(reqs, 1, "the check alone, nothing written");
    assert_eq!(count(&fake, "SELECT COUNT(*) AS n FROM listing_counts"), 0);
}

/// Running 0021 again by hand after 0022 puts back 0021's settings triggers under their
/// names: present, but they miss edits made while off, so the check names them.
#[test]
fn settings_triggers_from_0021_after_0022_stop_the_heal() {
    let fake = set_up();
    site_of(|s| fake.exec(DB, s), 50);
    fake.exec(
        DB,
        include_str!("../../../../migrations/0021_multilang.sql"),
    );
    let (r, batches, reqs) = sync(&fake, "0021 again");
    let Err(e) = r else { panic!("{r:?}") };
    // 0021 also puts back its two posts triggers, which write fallback rows while by_lang.
    assert!(
        e.contains(
            "MissingTriggers([\"listing_post_delete\", \"listing_post_update\", \
             \"listing_langs_insert\", \"listing_langs_update\", \"listing_langs_delete\"])"
        ),
        "{e}"
    );
    assert!(batches.is_empty());
    assert_eq!(reqs, 1, "the check alone, nothing written");
    // Running 0022 again puts its settings bodies back, still without 0028's rule.
    fake.exec(
        DB,
        include_str!("../../../../migrations/0022_multilang_dirty.sql"),
    );
    let (r, _, _) = sync(&fake, "0022 again");
    let Err(e) = r else { panic!("{r:?}") };
    assert!(
        e.contains(
            "MissingTriggers([\"listing_post_delete\", \"listing_post_update\", \
             \"listing_langs_insert\", \"listing_langs_update\", \"listing_langs_delete\"])"
        ),
        "{e}"
    );
    // And 0028 again puts every body back.
    fake.exec(
        DB,
        include_str!("../../../../migrations/0028_listing_no_fallback.sql"),
    );
    let (r, _, _) = sync(&fake, "0028 again");
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn no_posts_is_three_requests() {
    let fake = set_up();
    let (r, _, reqs) = sync(&fake, "empty");
    assert_eq!(r, Ok(c(0, 0)));
    assert_eq!(reqs, 3);
}

/// Multilang off (0021): the heal reads and writes the listed language only. Frozen rows,
/// corrupted on purpose, are neither counted as drift nor touched, nor is 0022's dirty set;
/// turning `by_lang` back on rebuilds the dirty groups, and the next heal (`blog` runs one on
/// every deploy) the hand-made corruption, which no trigger saw.
#[test]
fn heal_leaves_frozen_languages_alone() {
    let fake = set_up();
    site_of(|s| fake.exec(DB, s), 400);
    fake.exec(
        DB,
        "UPDATE settings SET value_json = '\"off\"' WHERE key = 'multilang';",
    );
    assert_eq!(
        count(&fake, "SELECT COUNT(*) AS n FROM listing_frozen"),
        2,
        "vi and fr"
    );
    fake.exec(
        DB,
        "UPDATE listing SET published_at = 0 WHERE lang = 'vi' AND grp % 3 = 0; \
         DELETE FROM tag_listing WHERE lang = 'fr' AND tag_id = 3; \
         UPDATE listing_counts SET entries = 99 WHERE lang = 'vi' AND kind = 'author'; \
         INSERT INTO listing VALUES (999999, 'fr', 1, 0, 1, 900, NULL, NULL, 1);",
    );
    let frozen = || {
        let st = fake.state();
        rule::frozen_rows(st.sqlite.get(DB).unwrap())
    };
    // A write while off: its group goes in the set.
    fake.exec(DB, "UPDATE posts SET pinned = 1 WHERE id = 11;");
    let set = || {
        let st = fake.state();
        rule::rows(
            st.sqlite.get(DB).unwrap(),
            "SELECT grp, since FROM listing_dirty ORDER BY grp",
            "",
        )
    };
    let dirty = set();
    assert_eq!(dirty.len(), 2, "the run row and post 11's group: {dirty:?}");
    let before = frozen();
    let (r, _, _) = sync(&fake, "off, frozen corrupted");
    // 200 groups and the frozen stray's (the batch bounds read every group id); none written.
    assert_eq!(r, Ok(c(201, 0)), "nothing to heal in en");
    assert_eq!(frozen(), before, "frozen rows untouched");
    // Drift in the listed language is healed; the frozen rows still stay as they are.
    fake.exec(
        DB,
        "UPDATE listing SET published_at = 0 WHERE lang = 'en' AND grp % 7 = 0;",
    );
    let (r, _, _) = sync(&fake, "off, en drift");
    assert!(r.as_ref().is_ok_and(|n| n.written > 0), "{r:?}");
    assert_eq!(frozen(), before);
    assert_eq!(set(), dirty, "the heal leaves the dirty set alone");
    {
        let st = fake.state();
        let en = ["en".to_owned()];
        assert_eq!(
            rule::drift(st.sqlite.get(DB).unwrap(), &en),
            Vec::<String>::new()
        );
    }
    fake.exec(
        DB,
        "UPDATE settings SET value_json = '\"by_lang\"' WHERE key = 'multilang';",
    );
    assert_eq!(count(&fake, "SELECT COUNT(*) AS n FROM listing_dirty"), 0);
    assert_eq!(count(&fake, "SELECT COUNT(*) AS n FROM listing_frozen"), 0);
    assert!(
        !drift(&fake).is_empty(),
        "hand corruption outside the dirty groups stays until the heal"
    );
    let (r, _, _) = sync(&fake, "on, corruption left");
    assert!(r.as_ref().is_ok_and(|n| n.written > 0), "{r:?}");
    assert_eq!(
        drift(&fake),
        Vec::<String>::new(),
        "healed like a fresh build"
    );
}
