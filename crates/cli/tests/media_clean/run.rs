//! `blog media clean` end to end against the fake Cloudflare API: refused while anonymity mode
//! is off, nothing left, files kept, the estimate, the backup and its manifest check before any
//! R2 write, a whole run, batches within both caps, and an item dropped for a conflict.

use super::{
    Clock, DB, Watch, clean_objects, commit_logs, go, has_object, keys_of, media, object_body, ok,
    original_key, plant, post_markdown, post_naming, puts, run_with, set_up, site_with, size_key,
    trash_keys,
};
use crate::backup::put_object;
use plumblog_cli::text::Code;
use serde_json::Value;
use std::cell::RefCell;

fn text(v: &Value) -> &str {
    v.as_str().unwrap()
}

#[test]
fn refused_while_anonymity_mode_is_off_and_nothing_changes() {
    let (fake, dir) = set_up();
    plant(&fake, 1, 1);
    let before = media(&fake);
    let r = go(&fake, &dir, &Clock::new(), true);
    let e = r.result.expect_err("refused while the mode is off");
    assert_eq!(e.code, Code::MediaCleanAnonymityOff);
    assert!(e.message.contains("anonymity"), "{}", e.message);
    assert_eq!(media(&fake), before);
    assert_eq!(puts(&fake), 0, "no R2 write");
    assert!(clean_objects(&fake).is_empty());
    assert!(!dir.0.join("backups").exists(), "no backup taken");
}

#[test]
fn nothing_left_takes_no_backup_and_writes_nothing() {
    let (fake, dir) = site_with(2, 1);
    fake.exec(DB, "UPDATE media SET stripped = 1");
    let r = go(&fake, &dir, &Clock::new(), true);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.left), (0, 0));
    assert!(r.out.contains("Nothing to clean"), "{}", r.out);
    assert!(!dir.0.join("backups").exists(), "no backup taken");
    assert_eq!(puts(&fake), 0);
}

#[test]
fn a_file_is_never_cleaned_and_is_reported_as_kept() {
    let (fake, dir) = site_with(2, 1);
    fake.exec(DB, "UPDATE media SET stripped = 1 WHERE id = 1");
    // An older PDF: stripped = 0 like any item stored before the mode, but not a picture.
    fake.exec(
        DB,
        "UPDATE media SET kind = 'file', mime = 'application/pdf' WHERE id = 2",
    );
    let r = go(&fake, &dir, &Clock::new(), true);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.left), (0, 0));
    assert!(
        r.out.contains("1 file or video is left as it is"),
        "{}",
        r.out
    );
    assert!(r.out.contains("Nothing to clean"), "{}", r.out);
    assert_eq!(puts(&fake), 0, "the PDF was never staged");
    assert_eq!(text(&media(&fake)[1]["r2_key"]), original_key(2));
}

#[test]
fn the_estimate_gives_the_numbers_and_stops_without_yes() {
    // 3 items with 8 sizes: 27 files, 2 + 1 items per batch.
    let (fake, dir) = site_with(3, 8);
    let before = media(&fake);
    let r = go(&fake, &dir, &Clock::new(), false);
    let e = r.result.expect_err("no --yes");
    assert_eq!(e.code, Code::MediaCleanUnconfirmed);
    assert!(e.message.contains("--yes"), "{}", e.message);
    for want in [
        "3 images left to clean: 27 files,",
        "2 batches, each at most 6 images and 18 files.",
        "database rows read per batch",
        "On the Free plan (5,000,000 rows read a day)",
        "rows written in all; on the Free plan (100,000 rows written a day) that fits in 1 day.",
        "upload cap of 2\u{a0}GB a day: this fits in 1 day.",
        "Before anything changes, everything is backed up to backups/.",
    ] {
        assert!(r.out.contains(want), "missing {want:?} in:\n{}", r.out);
    }
    assert_eq!(media(&fake), before);
    assert_eq!(puts(&fake), 0);
    assert!(!dir.0.join("backups").exists(), "no backup before --yes");
}

#[test]
fn the_backup_is_taken_and_checked_before_any_r2_write() {
    let (fake, dir) = site_with(2, 1);
    let r = go(&fake, &dir, &Clock::new(), true);
    ok(&r);
    assert!(dir.0.join("backups/media/manifest.json").exists());
    assert!(r.out.contains("Backup checked"), "{}", r.out);
    // Before the first write the log holds the backup's read of every file of both items, and
    // only the first original's stage read.
    let log = fake.requests();
    let first_put = log
        .iter()
        .position(|q| q.method == "PUT" && q.path.contains("/objects/media-clean/"))
        .expect("a copy was written");
    let gets = |key: &str| {
        log[..first_put]
            .iter()
            .filter(|q| q.method == "GET" && q.path.ends_with(&format!("/objects/{key}")))
            .count()
    };
    assert_eq!(gets(&original_key(1)), 2, "backup, then stage");
    assert_eq!(
        gets(&size_key(1, 0)),
        1,
        "backup only: its copy comes after the original's"
    );
    assert_eq!(gets(&original_key(2)), 1, "backup only: not staged yet");
    assert_eq!(gets(&size_key(2, 0)), 1, "backup only: not staged yet");
}

#[test]
fn a_manifest_mismatch_stops_before_any_r2_write() {
    let (fake, dir) = site_with(2, 1);
    let cf = fake.handle();
    // Between the read and the backup item 2's size is replaced by another one: the backup
    // holds the new file, the run still expects the old.
    let after_read = move || {
        cf.exec(
            DB,
            &format!(
                r#"UPDATE media SET variants_json = '[{{"key":"{}","width":480,"height":10,"bytes":7,"mime":"image/webp"}}]' WHERE id = 2"#,
                size_key(2, 0)
            ),
        );
        put_object(&cf, &size_key(2, 0), "resized", None);
    };
    let watch = Watch {
        read: &after_read,
        ..Watch::none()
    };
    let r = run_with(&fake, &dir, &Clock::new(), true, &watch);
    let e = r.result.expect_err("mismatch");
    assert_eq!(e.code, Code::MediaCleanBackupMismatch);
    assert!(
        e.message.contains(&size_key(2, 0)) && e.message.contains("backups"),
        "{}",
        e.message
    );
    assert_eq!(puts(&fake), 0, "nothing was staged");
    assert!(media(&fake).iter().all(|m| m["stripped"] == 0));
}

#[test]
fn a_full_run_points_everything_at_the_cleaned_copies_and_deletes_the_old_files() {
    let (fake, dir) = site_with(2, 2);
    plant(&fake, 3, 1);
    fake.exec(DB, "UPDATE media SET stripped = 1 WHERE id = 3");
    let untouched = media(&fake)[2].clone();
    post_naming(
        &fake,
        "a ![x](/media/1/photo.webp) b ![y](/media/1/photo-480.webp) c ![z](/media/2/photo.webp) d ![w](/media/3/photo.webp)",
    );
    let old_keys: Vec<String> = media(&fake)[..2].iter().flat_map(keys_of).collect();
    assert_eq!(old_keys.len(), 6);

    // Right after the commit the old keys are queued, not yet deleted.
    let queued = RefCell::new(None);
    let cf = fake.handle();
    let after_commit = || {
        *queued.borrow_mut() = Some((trash_keys(&cf), old_keys.iter().all(|k| has_object(&cf, k))));
    };
    let watch = Watch {
        commit: &after_commit,
        ..Watch::none()
    };
    let clock = Clock::new();
    let r = run_with(&fake, &dir, &clock, true, &watch);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.already, s.skipped, s.left), (2, 0, 0, 0));

    let (queue, all_there) = queued.borrow().clone().expect("a commit landed");
    let mut want = old_keys.clone();
    want.sort();
    assert_eq!(queue, want, "every old key queued");
    assert!(all_there, "nothing deleted before the trash");

    let rows = media(&fake);
    let mut new_keys = Vec::new();
    for row in &rows[..2] {
        assert_eq!(row["stripped"], 1);
        assert!(row["clean_run"].is_string() && row["sha256"].is_null());
        for k in keys_of(row) {
            assert!(k.starts_with("media-clean/"), "{k}");
            assert!(has_object(&fake, &k));
            assert!(
                !object_body(&fake, &k).contains("owner"),
                "{k} still holds metadata"
            );
            new_keys.push(k);
        }
        let original = object_body(&fake, text(&row["r2_key"]));
        assert_eq!(i64::try_from(original.len()).unwrap(), row["bytes"]);
    }
    assert_eq!(rows[2], untouched, "an item already clean is left alone");
    new_keys.sort();
    assert_eq!(clean_objects(&fake), new_keys, "no spare copy is left");

    // Posts, their revisions and search text name the new files (the part after the last `/`).
    let name = |row: usize, k: usize| {
        let key = &keys_of(&rows[row])[k];
        key.rsplit('/').next().unwrap().to_string()
    };
    let md = post_markdown(&fake);
    assert!(
        md.contains(&format!("/media/1/{}", name(0, 0)))
            && md.contains(&format!("/media/1/{}", name(0, 1)))
            && md.contains(&format!("/media/2/{}", name(1, 0)))
            && md.contains("/media/3/photo.webp"),
        "{md}"
    );
    assert!(!md.contains("/media/1/photo"), "{md}");
    for sql in [
        "SELECT markdown AS t FROM revisions",
        "SELECT body AS t FROM posts_fts",
    ] {
        let t = text(&fake.sql(DB, sql)[0]["t"]).to_string();
        assert!(
            t.contains(&name(0, 0)) && !t.contains("/media/1/photo"),
            "{sql}: {t}"
        );
    }

    // The old files are gone once the trash ran; it waited for them to turn two minutes old.
    assert!(trash_keys(&fake).is_empty());
    assert!(old_keys.iter().all(|k| !has_object(&fake, k)));
    assert!(has_object(&fake, &original_key(3)), "item 3's files stay");
    let slept = clock.slept.borrow();
    assert!(
        !slept.is_empty() && slept.iter().all(|d| d.as_millis() >= 5_000),
        "{slept:?}"
    );
    assert!(r.out.contains("Deleted 6 old files."), "{}", r.out);

    // One log row for the batch, named for the run.
    let logs = commit_logs(&fake);
    assert_eq!(logs.len(), 1);
    assert!(text(&logs[0]["request_id"]).starts_with("cli-media-clean-"));
    assert_eq!(logs[0]["kind"], "content.changed");
    assert_eq!(
        logs[0]["actor_id"], 1,
        "the owner is the actor, as the Worker route wrote it"
    );
    let detail = text(&logs[0]["detail"]);
    assert!(
        detail.contains("media.clean") && detail.contains("1,2") && detail.contains("cli"),
        "{detail}"
    );
    assert_eq!(
        text(&logs[0]["request_id"]),
        format!("cli-media-clean-{}", text(&rows[0]["clean_run"]))
    );
}

#[test]
fn batches_respect_both_caps() {
    // Seven originals: 6 items fit one batch, the seventh goes to the next.
    let (fake, dir) = site_with(7, 0);
    let r = go(&fake, &dir, &Clock::new(), true);
    assert_eq!(ok(&r).cleaned, 7);
    let ids: Vec<String> = commit_logs(&fake)
        .iter()
        .map(|l| text(&l["detail"]).to_string())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(
        ids[0].contains("1,2,3,4,5,6") && !ids[0].contains('7'),
        "{ids:?}"
    );
    assert!(ids[1].contains('7') && !ids[1].contains("1,2"), "{ids:?}");

    // Three items of 9 files: two fit the 18-file cap, the third goes alone.
    let (fake, dir) = site_with(3, 8);
    let r = go(&fake, &dir, &Clock::new(), true);
    assert_eq!(ok(&r).cleaned, 3);
    let ids: Vec<String> = commit_logs(&fake)
        .iter()
        .map(|l| text(&l["detail"]).to_string())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids[0].contains("1,2") && !ids[0].contains('3'), "{ids:?}");
    assert!(ids[1].contains('3') && !ids[1].contains("1,2"), "{ids:?}");
}

#[test]
fn an_item_changed_between_stage_and_commit_is_dropped_and_the_rest_commit() {
    let (fake, dir) = site_with(3, 0);
    // The commit's own read of the rows is the first request naming ids 1, 2 and 3 together
    // (staging reads one item at a time): item 2 gets a size just before it.
    fake.sql_on_body(
        "[1,2,3]",
        DB,
        "UPDATE media SET variants_json = '{}' WHERE id = 2",
    );
    let r = go(&fake, &dir, &Clock::new(), true);
    let s = ok(&r);
    assert_eq!((s.cleaned, s.skipped, s.left), (2, 1, 1));
    assert!(r.out.contains("Image 2 skipped"), "{}", r.out);
    assert!(r.out.contains("Run blog media clean again"), "{}", r.out);
    let rows = media(&fake);
    assert_eq!(rows[1]["stripped"], 0);
    assert_eq!(text(&rows[1]["r2_key"]), original_key(2));
    assert!(has_object(&fake, &original_key(2)));
    assert_eq!(
        (rows[0]["stripped"].clone(), rows[2]["stripped"].clone()),
        (1.into(), 1.into())
    );
    // Item 2's staged copy was spare: the discard removed it.
    assert_eq!(clean_objects(&fake).len(), 2);
    assert_eq!(commit_logs(&fake).len(), 1);
}
