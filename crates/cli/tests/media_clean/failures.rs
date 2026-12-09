//! `blog media clean` when something stops it: the daily upload cap, a D1 error in the middle of
//! a commit batch (the fake's batches are not atomic, as the real REST API's), a recovery that
//! fails too, a cleaned copy lost after the batch, and a file in use that is missing when the
//! old files are to be deleted.

use super::{
    Clock, DB, Watch, clean_objects, cleaned_len, commit_logs, go, has_object, keys_of, media,
    object_body, ok, original_key, post_markdown, post_naming, run_with, set_cap, site_with,
    trash_keys, webp,
};
use crate::backup::put_object;
use crate::fake_cf::Failure as Cut;
use plumblog_cli::text::Code;
use std::cell::{Cell, RefCell};

const MD: &str = "a ![x](/media/1/photo.webp) b ![y](/media/2/photo.webp)";

#[test]
fn the_daily_upload_cap_stops_with_done_and_left_and_the_next_day_finishes() {
    let (fake, dir) = site_with(7, 0);
    // Room for six cleaned copies and not a seventh.
    let one = cleaned_len(&webp("o1"));
    set_cap(&fake, 7 * one - 1);
    let clock = Clock::new();
    let r = go(&fake, &dir, &clock, true);
    let e = r.result.expect_err("the cap is reached");
    assert_eq!(e.code, Code::MediaCleanStopped);
    assert!(
        e.message.contains("today's upload cap") && e.message.contains("Cleaned: 6; left: 1"),
        "{}",
        e.message
    );
    let stripped = |fake: &_| media(fake).iter().filter(|m| m["stripped"] == 1).count();
    assert_eq!(stripped(&fake), 6);
    let used = fake.sql(DB, "SELECT bytes FROM upload_usage");
    assert_eq!(
        used[0]["bytes"],
        6 * one,
        "the refused copy reserved nothing"
    );
    assert!(
        has_object(&fake, &original_key(7)),
        "the old files of the item left are untouched"
    );

    clock.now.set(clock.now.get() + 86_400_000);
    let r = go(&fake, &dir, &clock, true);
    assert_eq!(ok(&r).cleaned, 1);
    assert_eq!(stripped(&fake), 7);
}

/// Where a commit batch can stop: the first table the rewrite of names reaches, the trash
/// insert, and the log row, which is the batch's last statement.
const STOPS: [(&str, &str); 3] = [
    ("posts", "BEFORE UPDATE ON posts"),
    ("media_trash", "BEFORE INSERT ON media_trash"),
    ("system_log", "BEFORE INSERT ON system_log"),
];

#[test]
fn a_d1_error_in_the_middle_of_a_batch_puts_everything_back_and_a_rerun_finishes() {
    for (table, when) in STOPS {
        let (fake, dir) = site_with(3, 1);
        post_naming(&fake, MD);
        let before = media(&fake);
        // The next request carrying the commit's run name is the batch itself.
        fake.sql_on_body(
            "cli-media-clean-",
            DB,
            &format!("CREATE TRIGGER boom {when} BEGIN SELECT RAISE(ABORT, 'boom'); END;"),
        );
        let clock = Clock::new();
        let r = go(&fake, &dir, &clock, true);
        let e = r.result.expect_err("the batch failed");
        assert_ne!(
            e.code,
            Code::MediaCleanUnrecovered,
            "{table}: {}",
            e.message
        );
        assert_eq!(media(&fake), before, "{table}: rows put back");
        assert_eq!(post_markdown(&fake), MD, "{table}: names put back");
        assert!(trash_keys(&fake).is_empty(), "{table}");
        assert!(
            commit_logs(&fake).is_empty(),
            "{table}: the batch did not land"
        );
        assert!(
            before
                .iter()
                .flat_map(keys_of)
                .all(|k| has_object(&fake, &k)),
            "{table}: old files untouched"
        );

        fake.exec(DB, "DROP TRIGGER boom");
        let r = go(&fake, &dir, &clock, true);
        assert_eq!(ok(&r).cleaned, 3, "{table}: {}", r.out);
        let rows = media(&fake);
        assert!(rows.iter().all(|m| m["stripped"] == 1), "{table}");
        let mut keys: Vec<String> = rows.iter().flat_map(keys_of).collect();
        keys.sort();
        assert_eq!(
            clean_objects(&fake),
            keys,
            "{table}: no copy of the first try is left"
        );
        assert!(!post_markdown(&fake).contains("/media/1/photo"), "{table}");
        assert!(trash_keys(&fake).is_empty(), "{table}");
    }
}

#[test]
fn a_batch_whose_reply_was_lost_is_found_landed_and_the_run_goes_on() {
    let (fake, dir) = site_with(3, 1);
    post_naming(&fake, MD);
    // The batch ran to its end; only the reply never came.
    fake.fail_body("INSERT INTO media_trash", Cut::DropAfter);
    let r = go(&fake, &dir, &Clock::new(), true);
    assert_eq!(ok(&r).cleaned, 3, "{}", r.out);
    assert!(
        r.out.contains("This site did not report D1 rows"),
        "{}",
        r.out
    );
    assert!(media(&fake).iter().all(|m| m["stripped"] == 1));
    assert_eq!(commit_logs(&fake).len(), 1, "one batch, not sent again");
    assert!(!post_markdown(&fake).contains("/media/1/photo"));
    assert!(trash_keys(&fake).is_empty(), "old files deleted");
}

#[test]
fn a_recovery_that_fails_too_is_reported_with_what_is_kept() {
    let (fake, dir) = site_with(2, 1);
    post_naming(&fake, MD);
    let old: Vec<String> = media(&fake).iter().flat_map(keys_of).collect();
    fake.sql_on_body(
        "cli-media-clean-",
        DB,
        "CREATE TRIGGER boom BEFORE INSERT ON media_trash BEGIN SELECT RAISE(ABORT, 'boom'); END;",
    );
    // The recovery is the only request that deletes from the trash queue.
    fake.fail_body("DELETE FROM media_trash", Cut::Status(400));
    let r = go(&fake, &dir, &Clock::new(), true);
    let e = r.result.expect_err("not recovered");
    assert_eq!(e.code, Code::MediaCleanUnrecovered);
    assert!(e.message.contains("could not be put back"), "{}", e.message);
    for k in &old {
        assert!(
            e.message.contains(k.as_str()),
            "{k} not named in {}",
            e.message
        );
        assert!(has_object(&fake, k), "{k} must be kept");
    }
    assert!(
        trash_keys(&fake).is_empty(),
        "no old file was queued for deletion"
    );
}

#[test]
fn a_cleaned_copy_missing_after_the_batch_undoes_that_batch() {
    let (fake, dir) = site_with(2, 1);
    post_naming(&fake, MD);
    let before = media(&fake);
    let done = Cell::new(false);
    let cf = fake.handle();
    // Someone else's discard takes item 1's cleaned original just after the batch landed.
    let after_batch = |keys: &[String]| {
        if !done.replace(true) {
            let k = format!("plumblog-media/{}", keys[0]);
            cf.state().objects.remove(&k).expect("the copy was there");
        }
    };
    let watch = Watch {
        batch: &after_batch,
        ..Watch::none()
    };
    let r = run_with(&fake, &dir, &Clock::new(), true, &watch);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.skipped, s.left), (1, 1, 1));
    let rows = media(&fake);
    assert_eq!(rows[0], before[0], "item 1 is back on its old files");
    assert!(keys_of(&rows[0]).iter().all(|k| has_object(&fake, k)));
    assert_eq!(
        rows[1]["stripped"], 1,
        "the rest of the batch was sent again"
    );
    let md = post_markdown(&fake);
    assert!(md.contains("/media/1/photo.webp"), "{md}");
    assert!(!md.contains("/media/2/photo"), "{md}");
    assert_eq!(
        commit_logs(&fake).len(),
        2,
        "the first batch's row says it ran"
    );
    assert!(trash_keys(&fake).is_empty());
}

/// A run that stops at its trash because a file in use is gone, to be finished later.
fn cut_at_the_trash() -> (crate::fake_cf::Fake, super::TempDir, Clock, String, String) {
    let (fake, dir) = site_with(2, 1);
    let lost = RefCell::new(None);
    let cf = fake.handle();
    let after_commit = || {
        if lost.borrow().is_none() {
            let key = media(&cf)[0]["r2_key"].as_str().unwrap().to_string();
            let body = object_body(&cf, &key);
            cf.state().objects.remove(&format!("plumblog-media/{key}"));
            *lost.borrow_mut() = Some((key, body));
        }
    };
    let watch = Watch {
        commit: &after_commit,
        ..Watch::none()
    };
    let clock = Clock::new();
    let r = run_with(&fake, &dir, &clock, true, &watch);
    let e = r.result.expect_err("the trash refuses");
    assert_eq!(e.code, Code::MediaCleanMissing);
    let (key, body) = lost.into_inner().unwrap();
    assert!(e.message.contains(&key), "{}", e.message);
    (fake, dir, clock, key, body)
}

#[test]
fn the_trash_deletes_nothing_while_a_file_in_use_is_missing() {
    let (fake, _dir, _clock, _key, _body) = cut_at_the_trash();
    let old: Vec<String> = [1, 2]
        .iter()
        .flat_map(|id| [original_key(*id), super::size_key(*id, 0)])
        .collect();
    assert!(
        old.iter().all(|k| has_object(&fake, k)),
        "no old file deleted"
    );
    let mut queued = old.clone();
    queued.sort();
    assert_eq!(trash_keys(&fake), queued, "still queued");
}

#[test]
fn a_run_cut_after_its_commits_finishes_the_trash_on_the_next_run() {
    let (fake, dir, clock, key, body) = cut_at_the_trash();
    put_object(&fake, &key, &body, None);
    let r = go(&fake, &dir, &clock, true);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.left), (0, 0));
    assert!(r.out.contains("Finishing an earlier run"), "{}", r.out);
    assert!(r.out.contains("Deleted 4 old files."), "{}", r.out);
    assert!(trash_keys(&fake).is_empty());
    assert!(!has_object(&fake, &original_key(1)) && !has_object(&fake, &original_key(2)));
    assert!(
        media(&fake)
            .iter()
            .flat_map(keys_of)
            .all(|k| has_object(&fake, &k))
    );
}
