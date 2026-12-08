//! `blog media clean` end to end against the fakes: refused while anonymity mode is off, nothing
//! minted when nothing is left, the estimate, the backup before any stage and its manifest check,
//! batches within both caps, items dropped (already clean, conflict), resume after an
//! interrupted run, a clean stop at a daily limit, the trash wait and the final discard.

use super::{DB, NOW, assert_no_secret, revokes, set_up, tokens};
use crate::backup::{media as media_row, put_object};
use crate::fake_cf::Fake;
use crate::fake_site::{FakeSite, Inject, Item, SiteRequest};
use plumblog_cli::media_clean::{Options, Revoker};
use plumblog_cli::media_clean_run::{self, Hooks, Summary};
use plumblog_cli::migrations;
use plumblog_cli::setup::{Context, Failure};
use plumblog_cli::text::{Code, Text};
use plumblog_model::api::RouteId;
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A leftover copy of an earlier, interrupted run: in R2, named by no row.
const ORPHAN: &str = "media-clean/AAAAAAAAAAAAAAAAAAAAAA/00000000000000ff.jpg";

/// The column the server sets once an item holds only stripped data (#388 adds it to
/// migration 0029); added here until that lands below this branch.
fn with_stripped(fake: &Fake) {
    let has = fake
        .sql(DB, "SELECT name FROM pragma_table_info('media')")
        .iter()
        .any(|r| r["name"] == "stripped");
    if !has {
        fake.exec(
            DB,
            "ALTER TABLE media ADD COLUMN stripped INTEGER NOT NULL DEFAULT 0",
        );
    }
}

fn anonymity_on(fake: &Fake) {
    fake.exec(
        DB,
        "INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', 1)",
    );
}

/// `n` items with `sizes` sizes each, ids from 1, in D1 and R2 (originals 10 bytes, sizes 4);
/// the fake site knows them too. A commit there marks the rows stripped in D1, as the Worker's
/// does.
fn site_with(n: i64, sizes: usize) -> (Fake, super::TempDir, FakeSite) {
    let (fake, dir) = set_up();
    with_stripped(&fake);
    anonymity_on(&fake);
    let mut items = Vec::new();
    for id in 1..=n {
        let vkeys: Vec<String> = (0..sizes)
            .map(|v| format!("media/{id}/photo-{}.webp", 480 + v))
            .collect();
        let vs: Vec<(&str, &str)> = vkeys.iter().map(|k| (k.as_str(), "size")).collect();
        media_row(
            &fake,
            id,
            &format!("media/{id}/photo.jpg"),
            "0123456789",
            &vs,
        );
        items.push(Item {
            id,
            variants: sizes,
            clean: false,
        });
    }
    let site = FakeSite::start(items);
    mirror_commits(&fake, &site);
    (fake, dir, site)
}

/// Mirrors the fake site into D1 as the Worker writes it: a commit marks its rows stripped, and
/// `media_trash` holds the fake's trash queue after every answer.
fn mirror_commits(fake: &Fake, site: &FakeSite) {
    let cf = fake.handle();
    let st = site.shared();
    site.state().on_answer = Some(Box::new(move |r: &SiteRequest, status| {
        if r.route == Some(RouteId::MediaCleanCommit) && status == 200 {
            for it in r.body["items"].as_array().unwrap() {
                let id = it["id"].as_i64().unwrap();
                cf.exec(
                    DB,
                    &format!("UPDATE media SET stripped = 1 WHERE id = {id}"),
                );
            }
        }
        let trash = st.lock().unwrap_or_else(|_| unreachable!()).trash.clone();
        cf.exec(DB, "DELETE FROM media_trash");
        for k in trash {
            cf.exec(
                DB,
                &format!("INSERT INTO media_trash (key, media_id, at) VALUES ('{k}', 0, 1)"),
            );
        }
    }));
}

struct Ran {
    result: Result<Summary, Failure>,
    out: String,
}

/// A clock the injected sleep moves forward; every sleep is recorded.
struct Clock {
    now: Cell<i64>,
    slept: RefCell<Vec<Duration>>,
}

impl Clock {
    fn new() -> Self {
        Self {
            now: Cell::new(NOW),
            slept: RefCell::new(Vec::new()),
        }
    }
}

fn run_hooks(fake: &Fake, dir: &super::TempDir, opts: &Options, hooks: &Hooks) -> Ran {
    let mut c = super::client(fake, super::GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        // The backup's file is named by the second, so a re-run needs a later clock.
        now_ms: (hooks.now_ms)(),
        text: &text,
    };
    let mut buf = Vec::new();
    let result = media_clean_run::run(&mut c, None, &cx, &mut buf, opts, hooks);
    let out = String::from_utf8(buf).unwrap();
    assert_no_secret(fake, dir, &out);
    if let Err(e) = &result {
        assert!(!e.message.contains("plb_"), "{}", e.message);
    }
    Ran { result, out }
}

fn go(fake: &Fake, dir: &super::TempDir, site: &FakeSite, yes: bool) -> Ran {
    let clock = Clock::new();
    go_with(fake, dir, site, yes, &clock, &|_| {})
}

fn go_with(
    fake: &Fake,
    dir: &super::TempDir,
    site: &FakeSite,
    yes: bool,
    clock: &Clock,
    after_commit: &dyn Fn(&Revoker),
) -> Ran {
    let sleep = |d: Duration| {
        clock.slept.borrow_mut().push(d);
        clock
            .now
            .set(clock.now.get() + i64::try_from(d.as_millis()).unwrap());
    };
    let now = || clock.now.get();
    let hooks = Hooks {
        after_commit,
        sleep: &sleep,
        now_ms: &now,
        ..Hooks::real()
    };
    run_hooks(fake, dir, &opts(site, yes), &hooks)
}

fn opts(site: &FakeSite, yes: bool) -> Options {
    Options {
        site_base: Some(site.base.clone()),
        timeout: Duration::from_secs(5),
        yes,
        ..Options::default()
    }
}

fn ok(r: &Ran) -> &Summary {
    r.result
        .as_ref()
        .unwrap_or_else(|e| panic!("{:?}: {}\n{}", e.code, e.message, r.out))
}

fn routes(site: &FakeSite, route: RouteId) -> Vec<SiteRequest> {
    site.requests()
        .into_iter()
        .filter(|r| r.route == Some(route))
        .collect()
}

/// The item ids of each commit, in order.
fn commits(site: &FakeSite) -> Vec<Vec<i64>> {
    routes(site, RouteId::MediaCleanCommit)
        .iter()
        .map(|r| {
            r.body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["id"].as_i64().unwrap())
                .collect()
        })
        .collect()
}

fn all_revoked(fake: &Fake) -> bool {
    tokens(fake).iter().all(|t| t["revoked_at"].is_i64())
}

#[test]
fn refused_while_anonymity_mode_is_off_and_no_token_is_minted() {
    let (fake, dir) = set_up();
    with_stripped(&fake);
    media_row(&fake, 1, "media/1/photo.jpg", "0123456789", &[]);
    let site = FakeSite::start(vec![]);
    let r = go(&fake, &dir, &site, true);
    let e = r.result.expect_err("refused while the mode is off");
    assert_eq!(e.code, Code::MediaCleanAnonymityOff);
    assert!(e.message.contains("anonymity"), "{}", e.message);
    assert!(tokens(&fake).is_empty(), "no token minted");
    assert!(site.requests().is_empty());
}

#[test]
fn nothing_left_mints_no_token_and_takes_no_backup() {
    let (fake, dir, site) = site_with(2, 1);
    fake.exec(DB, "UPDATE media SET stripped = 1");
    let r = go(&fake, &dir, &site, true);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.left), (0, 0));
    assert!(r.out.contains("Nothing to clean"), "{}", r.out);
    assert!(tokens(&fake).is_empty(), "no token minted");
    assert!(site.requests().is_empty());
    assert!(!dir.0.join("backups").exists(), "no backup taken");
}

#[test]
fn a_file_is_never_cleaned_and_is_reported_as_kept() {
    let (fake, dir, site) = site_with(2, 1);
    fake.exec(DB, "UPDATE media SET stripped = 1 WHERE id = 1");
    // An older PDF: stripped = 0 like any item stored before the mode, but not a picture.
    fake.exec(
        DB,
        "UPDATE media SET kind = 'file', mime = 'application/pdf' WHERE id = 2",
    );
    let r = go(&fake, &dir, &site, true);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.left), (0, 0));
    assert!(
        r.out.contains("1 file or video is left as it is"),
        "{}",
        r.out
    );
    assert!(r.out.contains("Nothing to clean"), "{}", r.out);
    assert!(tokens(&fake).is_empty(), "no token minted");
    assert!(site.requests().is_empty(), "the PDF was never staged");
}

#[test]
fn the_estimate_gives_the_numbers_and_waits_for_yes() {
    // 2 items with 8 sizes and 1 more: 27 files, batches 2 + 1.
    let (fake, dir, site) = site_with(3, 8);
    site.state().rows_per_batch = Some(3_000_000);
    let r = go(&fake, &dir, &site, false);
    let e = r.result.expect_err("no --yes");
    assert_eq!(e.code, Code::MediaCleanUnconfirmed);
    assert!(e.message.contains("--yes"), "{}", e.message);
    for want in [
        "3 images left to clean: 27 files, 126 bytes.",
        "2 batches, each at most 6 images and 18 files.",
        "About 3,000,000 database rows read per batch, 6,000,000 for the batches.",
        "On the Free plan (5,000,000 rows read a day), that takes 2 days.",
        "Paid plans include 25 billion rows read a month",
        "upload cap of 2\u{a0}GB a day: this fits in 1 day.",
        "Each day the run stops at the limit",
    ] {
        assert!(r.out.contains(want), "missing {want:?} in:\n{}", r.out);
    }
    // One status call, with the cost; no stage, no backup; the token is gone.
    let reqs = site.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].route, Some(RouteId::MediaCleanStatus));
    assert_eq!(reqs[0].query, "cost=true");
    assert!(!dir.0.join("backups").exists());
    assert!(all_revoked(&fake));
}

#[test]
fn the_backup_runs_before_any_stage() {
    let (fake, dir, site) = site_with(2, 2);
    let cf = fake.handle();
    let root = dir.0.clone();
    // At the first stage: is the backup there (its record in D1, its manifest on disk), and
    // how many Cloudflare requests had been made.
    let seen: Arc<Mutex<Option<(bool, bool, usize)>>> = Arc::new(Mutex::new(None));
    let s2 = Arc::clone(&seen);
    let mirror = site.state().on_answer.take();
    let mut mirror = mirror.unwrap();
    site.state().on_answer = Some(Box::new(move |r: &SiteRequest, status| {
        if r.route == Some(RouteId::MediaCleanStage) {
            let mut s = s2.lock().unwrap();
            if s.is_none() {
                let record = !cf
                    .sql(DB, "SELECT 1 FROM settings WHERE key = 'last_backup'")
                    .is_empty();
                let manifest = root.join("backups/media/manifest.json").exists();
                *s = Some((record, manifest, cf.requests().len()));
            }
        }
        mirror(r, status);
    }));
    let r = go(&fake, &dir, &site, true);
    ok(&r);
    let (record, manifest, before) = seen.lock().unwrap().expect("a stage was sent");
    assert!(record && manifest, "backup done before the first stage");
    let gets: Vec<usize> = fake
        .requests()
        .iter()
        .enumerate()
        .filter(|(_, q)| q.method == "GET" && q.path.contains("/objects/media/"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(gets.len(), 6, "every file of both items was copied");
    assert!(gets.iter().all(|i| *i < before));
    assert!(r.out.contains("backups"), "says where:\n{}", r.out);
}

#[test]
fn a_manifest_mismatch_stops_before_any_stage() {
    let (fake, dir, site) = site_with(2, 1);
    let cf = fake.handle();
    // Between the read and the backup, item 2's size is re-encoded (another size).
    let after_read = move || {
        cf.exec(
            DB,
            r#"UPDATE media SET variants_json = '[{"key":"media/2/photo-480.webp","width":10,"height":10,"bytes":7,"mime":"image/webp"}]' WHERE id = 2"#,
        );
        put_object(&cf, "media/2/photo-480.webp", "resized", None);
    };
    let clock = Clock::new();
    let sleep = |_: Duration| {};
    let now = || clock.now.get();
    let hooks = Hooks {
        after_read: &after_read,
        sleep: &sleep,
        now_ms: &now,
        ..Hooks::real()
    };
    let r = run_hooks(&fake, &dir, &opts(&site, true), &hooks);
    let e = r.result.expect_err("mismatch");
    assert_eq!(e.code, Code::MediaCleanBackupMismatch);
    assert!(
        e.message.contains("media/2/photo-480.webp") && e.message.contains("backups"),
        "{}",
        e.message
    );
    assert!(
        routes(&site, RouteId::MediaCleanStage).is_empty(),
        "no stage"
    );
    assert!(all_revoked(&fake));
}

#[test]
fn each_batch_line_and_the_total_show_the_rows_d1_counted() {
    // The fake site answers 10 rows read and 2 written per old key (one key per item here).
    let (fake, dir, site) = site_with(7, 0);
    let r = go(&fake, &dir, &site, true);
    ok(&r);
    let has = |s: &str| assert!(r.out.contains(s), "{s}\n{}", r.out);
    has("Batch 1 of 2 done: D1 read 60 rows and wrote 12. Left: 1.");
    has("Batch 2 of 2 done: D1 read 10 rows and wrote 2. Left: 0.");
    has("D1 counted 70 rows read and 14 rows written in 2 of 2 batches (estimate for those: about");
}

#[test]
fn an_answer_without_d1_rows_is_not_shown_as_zero_and_not_counted() {
    let (fake, dir, site) = site_with(7, 0);
    site.state().omit_d1_rows = true;
    let r = go(&fake, &dir, &site, true);
    ok(&r);
    let has = |s: &str| assert!(r.out.contains(s), "{s}\n{}", r.out);
    has("Batch 1 of 2 done. Left: 1. (This site did not report D1 rows.)");
    assert!(!r.out.contains("D1 read"), "{}", r.out);
    assert!(!r.out.contains("D1 counted"), "{}", r.out);
}

#[test]
fn the_total_names_the_measured_batches_and_drops_an_estimate_of_zero() {
    let (fake, dir, site) = site_with(7, 0);
    let r = go(&fake, &dir, &site, true);
    ok(&r);
    // Two batches measured, per batch 1000 estimated rows read.
    let want = "70 rows read and 14 rows written in 2 of 2 batches (estimate for those: about 2,000 read).";
    assert!(r.out.contains(want), "{}", r.out);

    let (fake, dir, site) = site_with(7, 0);
    site.state().rows_per_batch = Some(0);
    let r = go(&fake, &dir, &site, true);
    ok(&r);
    assert!(
        r.out.contains("14 rows written in 2 of 2 batches."),
        "{}",
        r.out
    );
    assert!(!r.out.contains("estimate for those"), "{}", r.out);
}

#[test]
fn batches_respect_both_caps() {
    let (fake, dir, site) = site_with(7, 0);
    ok(&go(&fake, &dir, &site, true));
    assert_eq!(commits(&site), vec![vec![1, 2, 3, 4, 5, 6], vec![7]]);

    let (fake, dir, site) = site_with(3, 8);
    let r = go(&fake, &dir, &site, true);
    assert_eq!(ok(&r).cleaned, 3);
    assert_eq!(commits(&site), vec![vec![1, 2], vec![3]]);
    // Each item: the original first, then each size with the original's stem.
    let stages = routes(&site, RouteId::MediaCleanStage);
    assert_eq!(stages.len(), 27);
    assert_eq!(stages[0].body["part"], "original");
    assert_eq!(stages[1].body["part"], 0);
    assert!(stages[1].body["stem"].is_string());
    let first = &routes(&site, RouteId::MediaCleanCommit)[0].body["items"][0];
    assert_eq!(first["variants"].as_array().unwrap().len(), 8);
    assert!(first["original"]["etag"].is_string());
    assert!(site.state().violations.is_empty());
}

#[test]
fn a_stage_answering_clean_drops_the_item() {
    let (fake, dir, site) = site_with(3, 1);
    site.state().items[1].clean = true;
    let r = go(&fake, &dir, &site, true);
    let s = ok(&r);
    assert_eq!(commits(&site), vec![vec![1, 3]]);
    assert_eq!(s.cleaned, 2);
    assert!(r.out.contains("Image 2 is already clean"), "{}", r.out);
}

#[test]
fn a_conflict_on_one_item_is_reported_and_the_rest_commit() {
    let (fake, dir, site) = site_with(3, 0);
    site.inject(RouteId::MediaCleanCommit, Inject::Conflict(2));
    let r = go(&fake, &dir, &site, true);
    let s = ok(&r);
    assert_eq!(commits(&site), vec![vec![1, 2, 3], vec![1, 3]]);
    assert_eq!((s.cleaned, s.skipped), (2, 1));
    assert!(r.out.contains("Image 2 skipped"), "{}", r.out);
    // Its staged copy is discarded at the end (or kept as young, to discard later).
    let discards = routes(&site, RouteId::MediaCleanDiscard);
    assert_eq!(discards.len(), 1);
    let keys = discards[0].body["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1);
    assert!(keys[0].as_str().unwrap().starts_with("media-clean/"));
}

#[test]
fn a_rerun_after_an_interrupted_run_cleans_only_the_rest() {
    let (fake, dir, site) = site_with(7, 0);
    put_object(&fake, ORPHAN, "left by a run", None);
    let clock = Clock::new();
    let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        go_with(&fake, &dir, &site, true, &clock, &|_| {
            panic!("interrupted after the first commit")
        })
    }));
    assert!(first.is_err(), "the first run was cut short");
    assert!(all_revoked(&fake), "the cut run's token is revoked");
    assert_eq!(commits(&site), vec![vec![1, 2, 3, 4, 5, 6]]);

    let before = site.requests().len();
    let later = Clock::new();
    later.now.set(NOW + 60_000);
    let r = go_with(&fake, &dir, &site, true, &later, &|_| {});
    let s = ok(&r);
    assert_eq!((s.cleaned, s.left), (1, 0));
    let again: Vec<SiteRequest> = site.requests()[before..].to_vec();
    let staged: Vec<&str> = again
        .iter()
        .filter(|q| q.route == Some(RouteId::MediaCleanStage))
        .map(|q| q.path.as_str())
        .collect();
    assert_eq!(staged, vec!["/api/v1/media/7/clean/stage"]);
    // The leftover copy of the cut run goes in the final discard, the last call.
    let last = again.last().unwrap();
    assert_eq!(last.route, Some(RouteId::MediaCleanDiscard));
    assert_eq!(last.body["keys"], serde_json::json!([ORPHAN]));
    assert!(
        r.out.contains("1 image left to clean: 1 file, 10 bytes."),
        "{}",
        r.out
    );
}

#[test]
fn a_daily_quota_stops_cleanly_with_done_and_left() {
    let (fake, dir, site) = site_with(7, 0);
    // The 7th original (the second batch's first stage) hits today's upload cap.
    let n = Arc::new(Mutex::new(0));
    let n2 = Arc::clone(&n);
    let mut mirror = site.state().on_answer.take().unwrap();
    let st = site.shared();
    site.state().on_answer = Some(Box::new(move |r: &SiteRequest, status| {
        if r.route == Some(RouteId::MediaCleanStage) {
            let mut n = n2.lock().unwrap();
            *n += 1;
            if *n == 6 {
                st.lock()
                    .unwrap_or_else(|_| unreachable!())
                    .inject
                    .push_back((RouteId::MediaCleanStage, Inject::Quota));
            }
        }
        mirror(r, status);
    }));
    let r = go(&fake, &dir, &site, true);
    let e = r.result.expect_err("stopped at the limit");
    assert_eq!(e.code, Code::MediaCleanStopped);
    assert!(e.message.contains("Cleaned: 6; left: 1"), "{}", e.message);
    assert!(
        e.message.contains("upload cap") && e.message.contains("midnight UTC"),
        "{}",
        e.message
    );
    assert!(all_revoked(&fake));
    assert_eq!(revokes(&fake), 2, "the estimate's token and the run's");
    assert_eq!(commits(&site), vec![vec![1, 2, 3, 4, 5, 6]]);
}

#[test]
fn the_d1_daily_limit_stops_with_the_reset_time() {
    let (fake, dir, site) = site_with(2, 0);
    site.inject(RouteId::MediaCleanCommit, Inject::D1Limit);
    let r = go(&fake, &dir, &site, true);
    let e = r.result.expect_err("stopped at the limit");
    assert_eq!(e.code, Code::MediaCleanStopped);
    assert!(e.message.contains("Cleaned: 0; left: 2"), "{}", e.message);
    // resets_at 1_790_006_400_000 ms.
    assert!(
        e.message.contains("It resets at 2026-09-21 16:00 UTC"),
        "{}",
        e.message
    );
    assert!(all_revoked(&fake));
}

/// The last batch committed, then the run was cut during the trash wait (a Ctrl-C there, or
/// the young-wait limit). Nothing is left to clean, but the old files and spare copies are: a
/// re-run deletes them.
#[test]
fn a_rerun_after_a_cut_during_trash_finishes_trash_and_discard() {
    let (fake, dir, site) = site_with(2, 0);
    put_object(&fake, ORPHAN, "left by a run", None);
    site.state().young = true;
    let clock = Clock::new();
    let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let sleep = |_: Duration| panic!("Ctrl-C during the trash wait");
        let now = || clock.now.get();
        let hooks = Hooks {
            sleep: &sleep,
            now_ms: &now,
            ..Hooks::real()
        };
        run_hooks(&fake, &dir, &opts(&site, true), &hooks)
    }));
    assert!(first.is_err(), "the first run was cut short");
    assert_eq!(commits(&site), vec![vec![1, 2]]);
    assert_eq!(
        site.state().trash.len(),
        2,
        "the old originals wait in trash"
    );
    assert!(all_revoked(&fake));
    site.state().young = false;

    // Without --yes: the finish is announced, nothing is deleted.
    let before = site.requests().len();
    let later = Clock::new();
    later.now.set(NOW + 60_000);
    let r = go_with(&fake, &dir, &site, false, &later, &|_| {});
    assert!(
        r.out.contains("Finishing an earlier run: 2 old files"),
        "{}",
        r.out
    );
    let e = r.result.expect_err("no --yes");
    assert_eq!(e.code, Code::MediaCleanUnconfirmed);
    assert_eq!(site.requests().len(), before, "no call to the site");
    assert_eq!(site.state().trash.len(), 2);

    let backups = std::fs::read_dir(dir.0.join("backups")).unwrap().count();
    let later = Clock::new();
    later.now.set(NOW + 120_000);
    let r = go_with(&fake, &dir, &site, true, &later, &|_| {});
    let s = ok(&r);
    assert_eq!((s.cleaned, s.left), (0, 0));
    assert!(
        r.out.contains("Finishing an earlier run: 2 old files"),
        "{}",
        r.out
    );
    assert!(
        site.state().trash.is_empty(),
        "old files deleted:\n{}",
        r.out
    );
    let again: Vec<SiteRequest> = site.requests()[before..].to_vec();
    assert!(
        again
            .iter()
            .all(|q| q.route != Some(RouteId::MediaCleanStage)),
        "nothing staged"
    );
    let last = again.last().unwrap();
    assert_eq!(last.route, Some(RouteId::MediaCleanDiscard));
    assert_eq!(last.body["keys"], serde_json::json!([ORPHAN]));
    assert_eq!(
        std::fs::read_dir(dir.0.join("backups")).unwrap().count(),
        backups,
        "no new backup for a finish"
    );
    assert!(all_revoked(&fake));

    // Now there is nothing at all (the Worker's discard deleted the copy from R2): no token.
    let minted = tokens(&fake).len();
    fake.state().objects.retain(|k, _| !k.ends_with(ORPHAN));
    let r = go(&fake, &dir, &site, true);
    assert!(r.out.contains("Nothing to clean"), "{}", r.out);
    assert_eq!(tokens(&fake).len(), minted, "no token minted");
}

/// A finished site: every row names its cleaned copy under `media-clean/`, and R2 holds exactly
/// those. Nothing is spare: a re-run finds nothing, mints no token and never sends a live key to
/// discard (on a real site every row was skipped once, so every live copy looked spare).
#[test]
fn a_finished_site_has_nothing_spare() {
    const LIVE: &str = "media-clean/AAAAAAAAAAAAAAAAAAAAAA/0123456789abcdef.jpg";
    const LIVE_SIZE: &str = "media-clean/AAAAAAAAAAAAAAAAAAAAAA/0123456789abcdef-480-0a1b2c3d.webp";
    let (fake, dir, site) = site_with(1, 1);
    let variants = serde_json::json!([{"key": LIVE_SIZE, "width": 480, "height": 480, "bytes": 4, "mime": "image/webp"}]);
    fake.exec(
        DB,
        &format!(
            "UPDATE media SET stripped = 1, r2_key = '{LIVE}', variants_json = '{variants}' WHERE id = 1"
        ),
    );
    put_object(&fake, LIVE, "0123456789", None);
    put_object(&fake, LIVE_SIZE, "0123", None);
    let r = go(&fake, &dir, &site, true);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.left), (0, 0));
    assert!(r.out.contains("Nothing to clean"), "{}", r.out);
    assert!(tokens(&fake).is_empty(), "no token minted");
    assert!(
        routes(&site, RouteId::MediaCleanDiscard).is_empty(),
        "no live key sent to discard"
    );
}

/// A row whose sizes cannot be read still keeps its own copy (and every size sharing its stem)
/// out of discard: when in doubt, a key is in use.
#[test]
fn an_unreadable_row_still_keeps_its_copies() {
    const LIVE: &str = "media-clean/AAAAAAAAAAAAAAAAAAAAAA/0123456789abcdef.jpg";
    const LIVE_SIZE: &str = "media-clean/AAAAAAAAAAAAAAAAAAAAAA/0123456789abcdef-480-0a1b2c3d.webp";
    let (fake, dir, site) = site_with(1, 0);
    fake.exec(
        DB,
        &format!("UPDATE media SET stripped = 1, r2_key = '{LIVE}', variants_json = 'not json' WHERE id = 1"),
    );
    put_object(&fake, LIVE, "0123456789", None);
    put_object(&fake, LIVE_SIZE, "0123", None);
    put_object(&fake, ORPHAN, "left by a run", None);
    let r = go(&fake, &dir, &site, true);
    ok(&r);
    let discards = routes(&site, RouteId::MediaCleanDiscard);
    assert_eq!(discards.len(), 1, "{}", r.out);
    assert_eq!(discards[0].body["keys"], serde_json::json!([ORPHAN]));
}

/// Only spare copies are left (an interrupted run's, in R2, named by no row): a re-run
/// discards them.
#[test]
fn a_rerun_with_only_spare_copies_left_discards_them() {
    let (fake, dir, site) = site_with(1, 0);
    fake.exec(DB, "UPDATE media SET stripped = 1");
    put_object(&fake, ORPHAN, "left by a run", None);
    let r = go(&fake, &dir, &site, true);
    ok(&r);
    assert!(
        r.out
            .contains("Finishing an earlier run: 0 old files and 1 spare copy"),
        "{}",
        r.out
    );
    let discards = routes(&site, RouteId::MediaCleanDiscard);
    assert_eq!(discards.len(), 1);
    assert_eq!(discards[0].body["keys"], serde_json::json!([ORPHAN]));
    assert!(all_revoked(&fake));
}

/// The days on the Free plan count every read of the run, not only the batches': the
/// backup reads every row of every table it dumps.
#[test]
fn the_estimate_counts_the_backup_reads() {
    let total_of = |extra: usize| {
        let (fake, dir, site) = site_with(1, 0);
        for i in 0..extra {
            fake.exec(
                DB,
                &format!(
                    "INSERT INTO settings (key, value_json, updated_at) VALUES ('x{i}', '1', 1)"
                ),
            );
        }
        let r = go(&fake, &dir, &site, false);
        let line = r
            .out
            .lines()
            .find(|l| l.contains("rows read in all"))
            .unwrap_or_else(|| panic!("no total in:\n{}", r.out))
            .to_string();
        let nums: Vec<u64> = line
            .split(|c: char| !c.is_ascii_digit() && c != ',')
            .filter_map(|w| w.replace(',', "").parse().ok())
            .collect();
        (nums, line)
    };
    let (a, line_a) = total_of(0);
    let (b, line_b) = total_of(500);
    // "With the backup (B), this estimate (E) and deleting the old files (F): about T rows
    // read in all." 500 more rows: the backup reads them once, counting them for
    // the estimate once more.
    assert_eq!(a.len(), 4, "{line_a}");
    assert_eq!(b[0], a[0] + 500, "backup:\n{line_a}\n{line_b}");
    assert_eq!(b[1], a[1] + 500, "estimate:\n{line_a}\n{line_b}");
    assert_eq!(b[3], a[3] + 1000, "total:\n{line_a}\n{line_b}");
    assert_eq!(
        a[3],
        a.iter().take(3).sum::<u64>() + 1000,
        "batches: 1 x 1,000"
    );
}

#[test]
fn trash_waits_for_young_keys_then_finishes_and_discard_is_last() {
    let (fake, dir, site) = site_with(1, 1);
    put_object(&fake, ORPHAN, "left by a run", None);
    site.state().young = true;
    let clock = Clock::new();
    let st = site.shared();
    let sleep = |d: Duration| {
        clock.slept.borrow_mut().push(d);
        clock
            .now
            .set(clock.now.get() + i64::try_from(d.as_millis()).unwrap());
        st.lock().unwrap_or_else(|_| unreachable!()).young = false;
    };
    let now = || clock.now.get();
    let hooks = Hooks {
        sleep: &sleep,
        now_ms: &now,
        ..Hooks::real()
    };
    let r = run_hooks(&fake, &dir, &opts(&site, true), &hooks);
    ok(&r);
    let slept = clock.slept.borrow().clone();
    assert_eq!(slept.len(), 1, "{slept:?}");
    assert!(
        slept[0] >= Duration::from_secs(120) && slept[0] <= Duration::from_secs(130),
        "{slept:?}"
    );
    assert!(r.out.contains("Waiting"), "{}", r.out);
    let order: Vec<Option<RouteId>> = site
        .requests()
        .iter()
        .map(|q| q.route)
        .filter(|r| {
            matches!(
                r,
                Some(RouteId::MediaCleanTrash | RouteId::MediaCleanDiscard)
            )
        })
        .collect();
    assert_eq!(
        order,
        vec![
            Some(RouteId::MediaCleanTrash),
            Some(RouteId::MediaCleanTrash),
            Some(RouteId::MediaCleanDiscard)
        ]
    );
    assert!(site.state().trash.is_empty(), "old files deleted");
    assert_eq!(
        site.requests().last().unwrap().route,
        Some(RouteId::MediaCleanDiscard)
    );
}

/// Installed packages share the bucket (`packages/`): a run backs them up but never sends one
/// to discard and never deletes one.
#[test]
fn installed_package_files_are_never_discarded_or_deleted() {
    let (fake, dir, site) = site_with(1, 1);
    let body = "font bytes";
    let blob = format!("packages/blobs/{}", crate::backup::sha_hex(body.as_bytes()));
    put_object(&fake, &blob, body, None);
    put_object(&fake, ORPHAN, "left by a run", None);
    let r = go(&fake, &dir, &site, true);
    ok(&r);
    assert!(fake.state().objects.keys().any(|k| k.ends_with(&blob)));
    for d in routes(&site, RouteId::MediaCleanDiscard) {
        assert_eq!(d.body["keys"], serde_json::json!([ORPHAN]));
    }
    for req in fake.requests() {
        assert!(
            !(req.method == "DELETE" && req.path.contains("packages")),
            "{} {}",
            req.method,
            req.path
        );
    }
}
