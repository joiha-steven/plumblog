//! `blog posts rerender` (`crates/cli/src/rerender.rs`) over the fake D1 (real SQLite behind
//! the REST shape) on a database `blog setup` migrated: a post already stored as this renderer
//! stores it is never written, a stale one is written as a save would write it (without the
//! save's version, date or revision), and the command refuses a site serving another release.
//!
//! The sizes print their requests: `cargo test -p plumblog-cli --test cloudflare
//! rerender::sizes -- --nocapture`

mod drill;

use super::{GOOD, TempDir, client};
use crate::fake_cf::Fake;
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, site};
use plumblog_cli::d1::Database;
use plumblog_cli::migrations;
use plumblog_cli::release::VERSION;
use plumblog_cli::rerender::{self, BATCH, Counts};
use plumblog_cli::setup::{Context, Options as SetupOptions};
use plumblog_cli::state::{self, DeployRecord, RollbackRecord, SiteState};
use plumblog_cli::text::{Code, Text};
use plumblog_markdown::stored::stored;
use plumblog_store::search::fold;
use serde_json::{Map, Value};

const DB: &str = "db-1";

fn set_up() -> (Fake, TempDir) {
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
    (fake, dir)
}

fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// How a post is stored before the run.
enum Stored {
    /// Exactly as this renderer stores it, search row included.
    Fresh,
    /// As an older renderer stored it: other HTML and table of contents, an old excerpt.
    Stale,
}

/// A post `id` with `markdown`, stored `how`, version 3 and `updated_at` 7.
fn post(fake: &Fake, id: i64, markdown: &str, how: &Stored, excerpt_auto: Option<bool>) {
    let s = stored(markdown);
    let (html, toc, words, minutes, search) = match how {
        Stored::Fresh => (
            s.html.clone(),
            s.toc_json.clone(),
            s.word_count,
            s.reading_minutes,
            fold(&s.search_text),
        ),
        Stored::Stale => (
            "<p>old</p>".to_owned(),
            "[]".to_owned(),
            1,
            1,
            "old".to_owned(),
        ),
    };
    let excerpt = match (how, excerpt_auto) {
        (Stored::Fresh, Some(true)) => s.excerpt.clone(),
        (_, Some(false)) => "Written by hand".to_owned(),
        _ => "old".to_owned(),
    };
    let auto = excerpt_auto.map_or("NULL".to_owned(), |a| i64::from(a).to_string());
    fake.exec(
        DB,
        &format!(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, author_id, \
             title, markdown, html, toc_json, excerpt, excerpt_auto, word_count, \
             reading_minutes, created_at, updated_at, version) VALUES ({id}, 'post', {id}, \
             'en', 's{id}', 'draft', 1, 't', {}, {}, {}, {}, {auto}, {words}, {minutes}, 1, 7, \
             3); INSERT INTO posts_fts (rowid, title, body) VALUES ({id}, 't', {});",
            q(markdown),
            q(&html),
            q(&toc),
            q(&excerpt),
            q(&search),
        ),
    );
}

const CODE_POST: &str = "# Setup\n\nRun this:\n\n```rust\nfn main() {}\n```\n\n## Next\n\nDone.";

fn row(fake: &Fake, id: i64) -> Map<String, Value> {
    fake.sql(
        DB,
        &format!(
            "SELECT p.html, p.toc_json, p.word_count, p.reading_minutes, p.excerpt, p.version, \
             p.updated_at, f.body FROM posts p JOIN posts_fts f ON f.rowid = p.id \
             WHERE p.id = {id}"
        ),
    )[0]
    .clone()
}

fn content_version(fake: &Fake) -> i64 {
    fake.sql(DB, "SELECT content_version AS n FROM site")[0]["n"]
        .as_i64()
        .unwrap()
}

/// One run of the core: totals and the requests it made.
fn run(fake: &Fake, dry_run: bool) -> (Counts, usize) {
    run_within(fake, dry_run, u64::MAX)
}

fn run_within(fake: &Fake, dry_run: bool, budget: u64) -> (Counts, usize) {
    let mut cl = client(fake, GOOD);
    cl.set_account("acc1").unwrap();
    let db = Database::new(&cl, DB);
    let before = fake.requests().len();
    let total = rerender::run_batches(&db, dry_run, budget, |_| {}).unwrap();
    (total, fake.requests().len() - before)
}

#[test]
fn unchanged_posts_are_not_written() {
    let (fake, _dir) = set_up();
    post(&fake, 1, CODE_POST, &Stored::Fresh, Some(true));
    post(&fake, 2, "Plain *text*.", &Stored::Fresh, Some(false));
    let before = [row(&fake, 1), row(&fake, 2)];
    let (total, requests) = run(&fake, false);
    assert_eq!(
        total,
        Counts {
            read: 2,
            ..Counts::default()
        }
    );
    // One read, no write request at all.
    assert_eq!(requests, 1);
    assert_eq!([row(&fake, 1), row(&fake, 2)], before);
}

#[test]
fn stale_posts_are_written_as_a_save_would() {
    let (fake, _dir) = set_up();
    post(&fake, 1, CODE_POST, &Stored::Stale, Some(true));
    post(&fake, 2, CODE_POST, &Stored::Stale, Some(false));
    // Undecided: the excerpt stays as it is, the rest follows.
    post(&fake, 3, CODE_POST, &Stored::Stale, None);
    let revisions = fake.sql(DB, "SELECT count(*) AS n FROM revisions")[0]["n"].clone();
    let (total, _) = run(&fake, false);
    assert_eq!((total.read, total.changed, total.written), (3, 3, 3));
    assert_eq!(total.search_written, 3);
    let s = stored(CODE_POST);
    for (id, excerpt) in [(1, s.excerpt.as_str()), (2, "Written by hand"), (3, "old")] {
        let r = row(&fake, id);
        assert_eq!(r["html"], s.html.as_str(), "post {id}");
        assert_eq!(r["toc_json"], s.toc_json.as_str());
        assert_eq!(r["word_count"], s.word_count);
        assert_eq!(r["reading_minutes"], s.reading_minutes);
        assert_eq!(r["excerpt"], excerpt, "post {id}");
        assert_eq!(r["body"], fold(&s.search_text).as_str());
        // Not an edit: no new version, date or revision.
        assert_eq!(
            (r["version"].as_i64(), r["updated_at"].as_i64()),
            (Some(3), Some(7))
        );
    }
    assert_eq!(
        fake.sql(DB, "SELECT count(*) AS n FROM revisions")[0]["n"],
        revisions
    );
    // A second run finds nothing left.
    let (again, requests) = run(&fake, false);
    assert_eq!((again.changed, again.written, requests), (0, 0, 1));
}

#[test]
fn a_dry_run_writes_nothing() {
    let (fake, _dir) = set_up();
    post(&fake, 1, CODE_POST, &Stored::Stale, Some(true));
    let before = row(&fake, 1);
    let (total, requests) = run(&fake, true);
    assert_eq!((total.read, total.changed, total.written), (1, 1, 0));
    assert_eq!(requests, 1);
    assert_eq!(row(&fake, 1), before);
}

/// The renderer drops raw HTML, so a post whose Markdown still holds some (an import that did
/// not convert it all) is stored without it, by a save and by a re-render alike.
#[test]
fn raw_html_in_markdown_stays_dropped() {
    let (fake, _dir) = set_up();
    let md = "Hello <script>alert(1)</script> <b>world</b>.\n\n<div class=\"wp\">x</div>";
    post(&fake, 1, md, &Stored::Stale, Some(true));
    run(&fake, false);
    let html = row(&fake, 1)["html"].as_str().unwrap().to_owned();
    assert_eq!(html, stored(md).html);
    assert!(
        !html.contains("<script") && !html.contains("<div"),
        "{html}"
    );
}

/// A post whose new HTML would hold other media is left alone and named: its `post_media`
/// rows follow the HTML on a save, and a re-render never changes what blocks a deletion.
#[test]
fn a_media_change_is_left_alone() {
    let (fake, _dir) = set_up();
    post(&fake, 1, "![a](/media/5/a.jpg)", &Stored::Stale, Some(true));
    post(&fake, 2, CODE_POST, &Stored::Stale, Some(true));
    let before = row(&fake, 1);
    let (total, _) = run(&fake, false);
    assert_eq!(total.media_changed, vec![1]);
    assert_eq!((total.changed, total.written), (1, 1));
    assert_eq!(row(&fake, 1), before);
}

/// Pictures on consecutive lines used to be stored as one figure each; a re-render makes them
/// the gallery, with the same media set, so the run writes it instead of leaving it alone.
#[test]
fn consecutive_pictures_become_a_gallery() {
    let (fake, _dir) = set_up();
    let md = "![a](/media/5/a.jpg)\n![b](/media/6/b.jpg)\n";
    post(&fake, 1, md, &Stored::Fresh, Some(true));
    let old =
        "<p><img src=\"/media/5/a.jpg\" alt=\"a\">\n<img src=\"/media/6/b.jpg\" alt=\"b\"></p>\n";
    fake.exec(
        DB,
        &format!("UPDATE posts SET html = {} WHERE id = 1;", q(old)),
    );
    let (total, _) = run(&fake, false);
    assert!(total.media_changed.is_empty(), "{:?}", total.media_changed);
    assert_eq!((total.changed, total.written), (1, 1));
    let html = row(&fake, 1)["html"].as_str().unwrap().to_owned();
    assert!(
        html.starts_with("<ul class=\"gallery\">") && html.matches("<li>").count() == 2,
        "{html}"
    );
}

/// An edit between the read and the write wins: the compare-and-set on the version skips it.
#[test]
fn an_edit_made_meanwhile_wins() {
    let (fake, _dir) = set_up();
    post(&fake, 1, CODE_POST, &Stored::Stale, Some(true));
    fake.sql_on_body(
        "UPDATE posts SET html",
        DB,
        "UPDATE posts SET version = 4, html = '<p>edited</p>' WHERE id = 1;",
    );
    let (total, _) = run(&fake, false);
    assert_eq!(
        (total.changed, total.written, total.search_written),
        (1, 0, 0)
    );
    assert_eq!(row(&fake, 1)["html"], "<p>edited</p>");
}

/// `n` stale posts with a search row each.
fn stale_many(fake: &Fake, n: usize) {
    fake.exec(
        DB,
        &format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) \
             INSERT INTO posts (kind, translation_group, lang, slug, status, author_id, title, \
             markdown, html, excerpt, excerpt_auto, created_at, updated_at) \
             SELECT 'post', i, 'en', 's' || i, 'draft', 1, 't', 'Body ' || i || '.', 'h', 'x', \
             1, i, i FROM n; INSERT INTO posts_fts (rowid, title, body) \
             SELECT id, 't', 'h' FROM posts;"
        ),
    );
}

/// A run stops before the batch that would pass its budget, and the next run carries on
/// from there without writing the finished posts again.
#[test]
fn a_run_stops_at_its_budget_and_the_next_carries_on() {
    let (fake, _dir) = set_up();
    stale_many(&fake, 1_000);
    let (dry, _) = run_within(&fake, true, 0);
    assert_eq!(dry.rows, 1_000 * (1 + rerender::SEARCH_ROWS_GUESS));
    // Not even the first batch fits: nothing is written.
    let (none, _) = run_within(&fake, false, 0);
    assert_eq!((none.stopped, none.written, none.rows), (true, 0, 0));
    // The first batch fits its guess; later ones are judged by what the run measured.
    let budget = 100 * (1 + rerender::SEARCH_ROWS_GUESS);
    let (first, _) = run_within(&fake, false, budget);
    assert!(first.stopped, "{first:?}");
    assert!(first.written >= 100 && first.written < 1_000 && first.written % 100 == 0);
    assert!(first.rows <= budget, "{first:?}");
    let (rest, _) = run(&fake, false);
    assert!(!rest.stopped);
    assert_eq!((rest.read, rest.written), (1_000, 1_000 - first.written));
}

#[test]
fn sizes() {
    for n in [0usize, 250, 1_000] {
        let (fake, _dir) = set_up();
        if n > 0 {
            stale_many(&fake, n);
        }
        let (first, reqs) = run(&fake, false);
        let batches = n / BATCH + 1;
        println!(
            "{n} stale posts: {reqs} requests, {} posts written",
            first.written
        );
        assert_eq!(first.written, n as u64);
        assert_eq!(reqs, batches + n.div_ceil(BATCH));
        let (second, reqs) = run(&fake, false);
        println!(
            "{n} posts, second run: {reqs} requests, {} written",
            second.written
        );
        assert_eq!((second.written, reqs), (0, batches));
    }
}

fn deploy(release: Option<&str>, at: &str) -> DeployRecord {
    DeployRecord {
        at: at.to_owned(),
        outcome: "deployed".to_owned(),
        release: release.map(str::to_owned),
        ..DeployRecord::default()
    }
}

#[test]
fn serving_release_reads_the_last_switch() {
    let mut st = SiteState::default();
    assert_eq!(rerender::serving_release(&st), None);
    st.deploys
        .push(deploy(Some("0.1.1"), "2026-12-01T00:00:00Z"));
    st.deploys.push(DeployRecord {
        outcome: "failed".to_owned(),
        ..deploy(Some("0.1.2"), "2026-12-02T00:00:00Z")
    });
    assert_eq!(rerender::serving_release(&st), Some("0.1.1"));
    st.rollbacks.push(RollbackRecord {
        at: "2026-12-03T00:00:00Z".to_owned(),
        kind: "version".to_owned(),
        ..RollbackRecord::default()
    });
    assert_eq!(rerender::serving_release(&st), None);
    st.deploys.push(deploy(None, "2026-12-04T00:00:00Z"));
    assert_eq!(rerender::serving_release(&st), None);
}

fn command(fake: &Fake, dir: &TempDir, dry_run: bool) -> (Result<Counts, (Code, String)>, String) {
    let mut cl = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: 1,
        text: &text,
    };
    let mut out = Vec::new();
    let r =
        rerender::command(&mut cl, None, &cx, &mut out, dry_run).map_err(|f| (f.code, f.message));
    (r, String::from_utf8(out).unwrap())
}

#[test]
fn the_command_needs_the_site_on_this_release() {
    let (fake, dir) = set_up();
    post(&fake, 1, CODE_POST, &Stored::Stale, Some(true));
    let before = (row(&fake, 1), content_version(&fake));
    // Set up but never deployed by this release.
    let (r, _) = command(&fake, &dir, false);
    let (code, msg) = r.unwrap_err();
    assert_eq!(code, Code::RerenderReleaseMismatch);
    assert!(
        msg.contains(VERSION) && msg.contains("a release it did not record"),
        "{msg}"
    );
    state::update(&dir.0, &[], |st| {
        st.deploys
            .push(deploy(Some("0.0.1"), "2026-12-01T00:00:00Z"));
    })
    .unwrap();
    let (r, _) = command(&fake, &dir, false);
    let (code, msg) = r.unwrap_err();
    assert_eq!(code, Code::RerenderReleaseMismatch);
    // Names both releases and what to run.
    assert!(
        msg.contains("serving 0.0.1")
            && msg.contains("`blog update`")
            && msg.contains("`blog deploy`"),
        "{msg}"
    );
    assert_eq!((row(&fake, 1), content_version(&fake)), before);

    state::update(&dir.0, &[], |st| {
        st.deploys
            .push(deploy(Some(VERSION), "2026-12-02T00:00:00Z"));
    })
    .unwrap();
    let (r, out) = command(&fake, &dir, true);
    assert_eq!(r.unwrap().changed, 1);
    assert!(out.contains("Dry run: 1 of 1 posts would change"), "{out}");
    assert_eq!(content_version(&fake), before.1);

    let (r, out) = command(&fake, &dir, false);
    assert_eq!(r.unwrap().written, 1);
    assert!(out.contains("Done: 1 of 1 posts updated."), "{out}");
    // Bumped once, so cached pages show the new rendering.
    assert_eq!(content_version(&fake), before.1 + 1);
    let (r, _) = command(&fake, &dir, false);
    assert_eq!(r.unwrap().written, 0);
    assert_eq!(content_version(&fake), before.1 + 1);
}
