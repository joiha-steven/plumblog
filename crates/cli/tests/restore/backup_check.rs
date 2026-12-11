//! `blog backup check`: the newest weekly copy loaded into a scratch database and compared,
//! and the scratch database gone again whatever happened. The live database is never asked
//! anything. The dump is the hand-made one of `site_backup`.

use super::sealed::{KEY_FILE, upload_sealed_run};
use super::site_backup::{ORPHAN, RUN, plugin_dump, put_object, saved_files, seed, upload};
use super::{DB, NOW, TempDir, en, set_up};
use crate::deploy::FakeClock;
use crate::fake_cf::{Failure, Fake, Recorded};
use crate::seal::TEST_SECRET;
use crate::{GOOD, client};
use plumblog_cli::backup::check;
use plumblog_cli::migrations;
use plumblog_cli::setup::{Context, Failure as RunFailure};
use plumblog_cli::text::Code;

struct Ran {
    result: Result<(), RunFailure>,
    out: String,
    /// The requests of this run only (setup's are before it).
    sent: Vec<Recorded>,
}

fn check_run(fake: &Fake, dir: &TempDir, wanted: &str) -> Ran {
    check_run_with(fake, dir, wanted, check::Key::default())
}

fn check_run_with(fake: &Fake, dir: &TempDir, wanted: &str, key: check::Key) -> Ran {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = en();
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let n = fake.requests().len();
    let mut buf = Vec::new();
    let result = check::run(
        &mut c,
        None,
        wanted,
        key,
        &cx,
        &FakeClock::default(),
        &mut buf,
    );
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
        sent: fake.requests()[n..].to_vec(),
    }
}

fn code(r: &Ran) -> Code {
    match &r.result {
        Ok(()) => panic!("expected a failure, got success:\n{}", r.out),
        Err(e) => e.code,
    }
}

fn message(r: &Ran) -> String {
    r.result.as_ref().unwrap_err().message.clone()
}

/// A seeded site whose weekly dump (with an orphan the cleanup removes) is in R2.
fn site_with_run() -> (Fake, TempDir, String) {
    let (fake, dir, _) = set_up(&migrations::bundled());
    seed(&fake);
    let text = plugin_dump(&fake.state().sqlite[DB], ORPHAN);
    upload(&fake, RUN, &text, true);
    (fake, dir, text)
}

fn databases(fake: &Fake) -> Vec<String> {
    let st = fake.state();
    st.d1.iter().map(|d| d["name"].to_string()).collect()
}

fn made(r: &Ran) -> bool {
    r.sent
        .iter()
        .any(|r| r.method == "POST" && r.path.ends_with("/d1/database"))
}

/// Nothing asked the live database anything, and nothing was saved to `backups/`.
fn live_untouched(r: &Ran, dir: &TempDir) {
    assert!(
        !r.sent
            .iter()
            .any(|r| r.path.contains(&format!("/database/{DB}"))),
        "the live database was addressed"
    );
    assert!(saved_files(dir).is_empty(), "{:?}", saved_files(dir));
}

#[test]
fn a_clean_copy_restores_and_the_scratch_database_is_deleted() {
    let (fake, dir, _) = site_with_run();
    let before = databases(&fake);
    let r = check_run(&fake, &dir, "");
    assert!(
        r.result.is_ok(),
        "{:?}\n{}",
        r.result.err().map(|e| e.message),
        r.out
    );
    assert!(r.out.contains("restores cleanly"), "{}", r.out);
    assert!(r.out.contains("2026-12-06"), "{}", r.out);
    assert!(r.out.contains("plumblog-check-"), "{}", r.out);
    assert!(r.out.contains("Deleted the scratch database"), "{}", r.out);
    // The orphan the plugin's cleanup removed is a warning, as in restore.
    assert!(r.out.contains("post_tags 5 -> 4"), "{}", r.out);
    assert!(r.out.contains("integrity check: ok"), "{}", r.out);
    assert_eq!(databases(&fake), before, "the scratch database is gone");
    live_untouched(&r, &dir);
}

#[test]
fn a_damaged_part_is_refused_before_any_database_is_made() {
    let (fake, dir, text) = site_with_run();
    let first = fake.state().objects
        [&format!("plumblog-media/_plumblog/backups/{RUN}/part-00001.sql")]
        .body
        .clone();
    assert!(text.starts_with(&first));
    put_object(
        &fake,
        &format!("_plumblog/backups/{RUN}/part-00001.sql"),
        &first.replacen("-- plumblog", "-- plumblug", 1),
    );
    let r = check_run(&fake, &dir, "");
    assert_eq!(code(&r), Code::RestoreSiteBackupCorrupt, "{}", r.out);
    assert!(!made(&r), "no database before the copy checks out");
    live_untouched(&r, &dir);
}

#[test]
fn rows_that_differ_from_the_manifest_name_the_table_and_the_scratch_database_still_goes() {
    let (fake, dir, _) = site_with_run();
    let before = databases(&fake);
    // The import loses a search row after it ran, as a statement D1 skipped would.
    fake.state().after_import = Some("DELETE FROM posts_fts WHERE rowid = 1".into());
    let r = check_run(&fake, &dir, "");
    assert_eq!(code(&r), Code::BackupCheckDiffers, "{}", r.out);
    let m = message(&r);
    assert!(
        m.contains("posts_fts has 0 rows, the backup lists 1"),
        "{m}"
    );
    assert!(!r.out.contains("restores cleanly"), "{}", r.out);
    assert!(r.out.contains("Deleted the scratch database"), "{}", r.out);
    assert_eq!(databases(&fake), before);
    live_untouched(&r, &dir);
}

#[test]
fn no_finished_run_is_a_plain_message_and_nothing_is_made() {
    let (fake, dir, _) = set_up(&migrations::bundled());
    seed(&fake);
    // A run without its manifest never counts.
    let text = plugin_dump(&fake.state().sqlite[DB], ORPHAN);
    upload(&fake, RUN, &text, false);
    let r = check_run(&fake, &dir, "");
    assert_eq!(code(&r), Code::RestoreSiteBackupMissing, "{}", r.out);
    assert!(
        message(&r).contains("No finished weekly backup"),
        "{}",
        message(&r)
    );
    assert!(!made(&r));
    live_untouched(&r, &dir);
}

#[test]
fn a_failed_import_still_deletes_the_scratch_database() {
    let (fake, dir, _) = site_with_run();
    let before = databases(&fake);
    fake.state().import_error = Some("boom".into());
    let r = check_run(&fake, &dir, RUN);
    assert_eq!(code(&r), Code::BackupCheckImport, "{}", r.out);
    let m = message(&r);
    assert!(m.contains("boom"), "{m}");
    // restore's advice is about a live site and a database that still exists.
    for words in [
        "reset-credentials",
        "undo",
        "wrangler d1 delete",
        "rollback",
    ] {
        assert!(!m.contains(words), "{words}: {m}");
    }
    assert!(r.out.contains("Deleted the scratch database"), "{}", r.out);
    assert_eq!(databases(&fake), before);
    live_untouched(&r, &dir);
}

#[test]
fn an_import_that_never_finishes_never_points_at_the_live_site() {
    let (fake, dir, _) = site_with_run();
    let before = databases(&fake);
    fake.state().import_polls = usize::MAX;
    let r = check_run(&fake, &dir, RUN);
    assert_eq!(code(&r), Code::BackupCheckImport, "{}", r.out);
    let m = message(&r);
    assert!(m.contains("blog backup check"), "{m}");
    for words in [
        "reset-credentials",
        "undo",
        "wrangler d1 delete",
        "rollback",
    ] {
        assert!(!m.contains(words), "{words}: {m}");
    }
    assert!(!r.out.contains("reset-credentials"), "{}", r.out);
    assert!(r.out.contains("Deleted the scratch database"), "{}", r.out);
    assert_eq!(databases(&fake), before);
    live_untouched(&r, &dir);
}

fn add_database(fake: &Fake, name: &str) {
    fake.state()
        .d1
        .push(serde_json::json!({"uuid": format!("id-{name}"), "name": name}));
}

#[test]
fn scratch_databases_an_earlier_check_left_are_deleted_first_and_only_those() {
    let (fake, dir, _) = site_with_run();
    add_database(&fake, "plumblog-check-20260801t030000z");
    add_database(&fake, "plumblog-check-20260808t030000z");
    // Another check, started 5 minutes ago (the fake clock is 14:13:20), may be using it.
    add_database(&fake, "plumblog-check-20260921t140820z");
    // Not made by this command: kept.
    add_database(&fake, "plumblog-check-notes");
    add_database(&fake, "plumblog-checkpoint");
    add_database(&fake, "my-plumblog-check-20260801t030000z");
    let before = databases(&fake);
    let r = check_run(&fake, &dir, RUN);
    assert!(r.result.is_ok(), "{}\n{:?}", r.out, r.result.as_ref().err());
    assert!(r.out.contains("left 2 scratch database"), "{}", r.out);
    let after = databases(&fake);
    assert_eq!(after.len(), before.len() - 2, "{after:?}");
    for kept in [
        "plumblog-check-notes",
        "plumblog-checkpoint",
        "plumblog-check-20260921t140820z",
    ] {
        assert!(
            after.iter().any(|n| n.contains(kept)),
            "{kept} in {after:?}"
        );
    }
    live_untouched(&r, &dir);
}

#[test]
fn a_leftover_that_cannot_be_deleted_is_shown_and_the_check_goes_on() {
    let (fake, dir, _) = site_with_run();
    add_database(&fake, "plumblog-check-20260801t030000z");
    // The first delete (the leftover) fails; the check's own scratch database goes after.
    fake.fail_on("DELETE /accounts", Failure::Status(500));
    let r = check_run(&fake, &dir, RUN);
    assert!(r.out.contains("restores cleanly"), "{}", r.out);
    assert!(
        r.out.contains("plumblog-check-20260801t030000z") && r.out.contains("wrangler d1 delete"),
        "{}",
        r.out
    );
}

#[test]
fn a_lost_reply_to_the_create_says_a_scratch_database_may_exist_and_the_next_run_removes_it() {
    let (fake, dir, _) = site_with_run();
    fake.fail_on("POST /accounts", Failure::Drop);
    let r = check_run(&fake, &dir, RUN);
    assert_eq!(code(&r), Code::BackupCheckCreateUncertain, "{}", r.out);
    let m = message(&r);
    assert!(
        m.contains("plumblog-check-") && m.contains("next `blog backup check`"),
        "{m}"
    );
    assert!(!m.contains("reset-credentials"), "{m}");
    live_untouched(&r, &dir);
}

#[test]
fn a_scratch_database_that_cannot_be_deleted_is_named_with_how_to_remove_it() {
    let (fake, dir, _) = site_with_run();
    fake.fail_on("DELETE /accounts", Failure::Status(500));
    let r = check_run(&fake, &dir, "");
    assert_eq!(code(&r), Code::BackupCheckLeftover, "{}", r.out);
    let m = message(&r);
    assert!(
        m.contains("plumblog-check-") && m.contains("wrangler d1 delete"),
        "{m}"
    );
    assert!(
        r.out.contains("restores cleanly"),
        "the verdict still shows: {}",
        r.out
    );
}

#[test]
fn a_login_that_may_not_make_a_database_is_told_plainly_and_nothing_is_left() {
    let (fake, dir, _) = site_with_run();
    let before = databases(&fake);
    fake.fail_on("POST /accounts", Failure::Status(403));
    let r = check_run(&fake, &dir, RUN);
    assert!(r.result.is_err(), "{}", r.out);
    assert!(!r.out.contains("restores cleanly"), "{}", r.out);
    let m = message(&r);
    assert!(
        m.contains("D1") && m.contains("Edit"),
        "names the missing D1 Edit permission: {m}"
    );
    assert!(made(&r), "the failing call is the database create");
    assert!(
        !r.sent.iter().any(|r| r.method == "DELETE"),
        "nothing to delete when none was made"
    );
    assert_eq!(databases(&fake), before, "no scratch database was made");
    live_untouched(&r, &dir);
}

#[test]
fn an_encrypted_copy_needs_its_key_and_is_opened_in_memory_with_it() {
    let (fake, dir, _) = set_up(&migrations::bundled());
    let (run, _) = upload_sealed_run(&fake);
    let before = databases(&fake);
    let with = |file: Option<&str>| check::Key {
        file: file.map(std::path::PathBuf::from),
        text: None,
    };
    // No key: said plainly, before any database is made.
    let r = check_run_with(&fake, &dir, &run, with(None));
    assert_eq!(code(&r), Code::RestoreKeyNeeded, "{}", r.out);
    assert!(!made(&r));
    // Another key.
    let other = plumblog_cli::seal::SecretKey::generate().unwrap();
    std::fs::write(dir.0.join("other.key"), other.text()).unwrap();
    let r = check_run_with(&fake, &dir, &run, with(Some("other.key")));
    assert_eq!(code(&r), Code::RestoreWrongKey, "{}", r.out);
    assert!(!made(&r));
    // Its own key: the copy restores cleanly into the scratch database, which goes again.
    std::fs::write(dir.0.join(KEY_FILE), TEST_SECRET).unwrap();
    let r = check_run_with(&fake, &dir, &run, with(Some(KEY_FILE)));
    assert!(r.result.is_ok(), "{}\n{:?}", r.out, r.result.as_ref().err());
    assert!(r.out.contains("restores cleanly"), "{}", r.out);
    assert_eq!(databases(&fake), before);
    live_untouched(&r, &dir);
    assert!(
        !dir.0.join("backups").exists(),
        "nothing decrypted is saved"
    );
}

/// Nothing in an upload failure points at the live site or at `blog restore`.
fn no_restore_advice(r: &Ran) {
    let m = message(r);
    for words in [
        "blog restore",
        "restore again",
        "reset-credentials",
        "rollback",
    ] {
        assert!(!m.contains(words), "{words}: {m}");
    }
}

#[test]
fn a_copy_that_cannot_be_uploaded_is_told_without_restore_advice() {
    let (fake, dir, _) = site_with_run();
    let before = databases(&fake);
    fake.state().upload_status = Some(500);
    let r = check_run(&fake, &dir, RUN);
    assert_eq!(code(&r), Code::BackupCheckImport, "{}", r.out);
    no_restore_advice(&r);
    assert!(message(&r).contains("cannot be trusted"), "{}", message(&r));
    assert!(r.out.contains("Deleted the scratch database"), "{}", r.out);
    assert_eq!(databases(&fake), before);
    live_untouched(&r, &dir);
}

#[test]
fn a_copy_that_arrives_damaged_is_told_without_restore_advice() {
    let (fake, dir, _) = site_with_run();
    let before = databases(&fake);
    fake.state().upload_etag = Some("0123456789abcdef0123456789abcdef".into());
    let r = check_run(&fake, &dir, RUN);
    assert_eq!(code(&r), Code::BackupCheckImport, "{}", r.out);
    no_restore_advice(&r);
    assert!(message(&r).contains("checksum"), "{}", message(&r));
    assert_eq!(databases(&fake), before);
    live_untouched(&r, &dir);
}

#[test]
fn a_refused_import_request_is_told_in_cloudflares_words_without_restore_advice() {
    let (fake, dir, _) = site_with_run();
    let before = databases(&fake);
    fake.fail_on("/import", Failure::Status(500));
    let r = check_run(&fake, &dir, RUN);
    assert!(r.result.is_err(), "{}", r.out);
    no_restore_advice(&r);
    assert_eq!(databases(&fake), before);
    live_untouched(&r, &dir);
}
