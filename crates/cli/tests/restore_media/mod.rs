//! `blog restore --media` against the fake API: the plan without `--yes` (no R2 call), puts
//! with their content type and a read-back, kept and conflicting objects, and every local
//! check that keeps a bad file out of R2.

use super::{GOOD, TempDir, client};
use crate::backup::{BUCKET, Ran, backup, media, ok, put_object, row, set_up, sha_hex};
use crate::fake_cf::{Failure, Fake};
use plumblog_cli::migrations;
use plumblog_cli::restore::media::{Options, run};
use plumblog_cli::setup::Context;
use plumblog_cli::text::{Code, Text};
use std::path::{Path, PathBuf};

const NOW: i64 = 1_790_000_100_000;

fn restore_with(fake: &Fake, dir: &TempDir, opts: &Options) -> Ran {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let mut buf = Vec::new();
    let result = run(&mut c, None, opts, &cx, &mut buf);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    }
}

fn restore(fake: &Fake, dir: &TempDir, yes: bool) -> Ran {
    restore_with(fake, dir, &Options { from: None, yes })
}

fn code(r: &Ran) -> Code {
    match &r.result {
        Ok(()) => panic!("expected an error\n{}", r.out),
        Err(e) => e.code,
    }
}

/// The object requests since request number `skip`, as `METHOD path`.
fn object_calls(fake: &Fake, skip: usize) -> Vec<String> {
    fake.requests()[skip..]
        .iter()
        .filter(|r| r.path.contains("/objects/"))
        .map(|r| format!("{} {}", r.method, r.path))
        .collect()
}

fn puts(fake: &Fake, skip: usize) -> Vec<String> {
    object_calls(fake, skip)
        .into_iter()
        .filter(|c| c.starts_with("PUT "))
        .collect()
}

fn r2(fake: &Fake, key: &str) -> Option<String> {
    fake.state()
        .objects
        .get(&format!("{BUCKET}/{key}"))
        .map(|o| o.body.clone())
}

/// R2 emptied, as after losing the bucket.
fn empty_r2(fake: &Fake) {
    fake.state().objects.clear();
}

fn media_file(dir: &TempDir, key: &str) -> PathBuf {
    dir.0.join("backups/media").join(key)
}

/// Every file under `root`, with its bytes, so a test can prove nothing was written there.
fn snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// A set-up site with one image (an original and a variant) backed up, then R2 emptied.
fn backed_up() -> (Fake, TempDir) {
    let (fake, dir) = set_up();
    media(
        &fake,
        1,
        "media/a/a.png",
        "AAAA",
        &[("media/a/a-480.webp", "aa")],
    );
    ok(&backup(&fake, &dir));
    empty_r2(&fake);
    (fake, dir)
}

#[test]
fn without_yes_only_the_plan_is_printed_and_r2_is_not_called() {
    let (fake, dir) = backed_up();
    let before = snapshot(&dir.0.join("backups"));
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, false);
    assert_eq!(code(&r), Code::RestoreMediaUnconfirmed);
    assert!(
        r.out
            .contains("2 files (6 bytes) are in the backup and verified; 0 are missing"),
        "{}",
        r.out
    );
    let calls = object_calls(&fake, skip);
    assert!(calls.is_empty(), "{calls:?}");
    assert!(r2(&fake, "media/a/a.png").is_none());
    assert_eq!(snapshot(&dir.0.join("backups")), before);
    assert!(crate::lock_is_free(&dir.0), "the run released the lock");
}

#[test]
fn absent_objects_are_put_with_their_content_type_and_read_back() {
    let (fake, dir) = backed_up();
    let before = snapshot(&dir.0.join("backups"));
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    ok(&r);
    assert!(
        r.out
            .contains("Media: 2 files put back (6 bytes), 0 already in R2"),
        "{}",
        r.out
    );
    assert!(r.out.contains("Media restore complete"), "{}", r.out);
    // One progress line per object put.
    assert!(
        r.out.contains("media/a/a.png: put back (4 bytes)."),
        "{}",
        r.out
    );
    assert!(
        r.out.contains("media/a/a-480.webp: put back (2 bytes)."),
        "{}",
        r.out
    );
    assert_eq!(r2(&fake, "media/a/a.png").as_deref(), Some("AAAA"));
    assert_eq!(r2(&fake, "media/a/a-480.webp").as_deref(), Some("aa"));
    // Each key: read (absent), put, read back.
    let calls = object_calls(&fake, skip);
    let path = "/accounts/acc1/r2/buckets/plumblog-media/objects/media/a/";
    assert_eq!(
        calls,
        [
            format!("GET {path}a.png"),
            format!("PUT {path}a.png"),
            format!("GET {path}a.png"),
            format!("GET {path}a-480.webp"),
            format!("PUT {path}a-480.webp"),
            format!("GET {path}a-480.webp"),
        ],
    );
    let types: Vec<String> = fake.requests()[skip..]
        .iter()
        .filter(|r| r.method == "PUT")
        .map(|r| r.header("content-type").unwrap_or("").to_string())
        .collect();
    assert_eq!(types, ["image/png", "image/webp"]);
    // The backup folder is only read.
    assert_eq!(snapshot(&dir.0.join("backups")), before);
}

#[test]
fn a_second_run_keeps_identical_objects_and_puts_nothing() {
    let (fake, dir) = backed_up();
    ok(&restore(&fake, &dir, true));
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    ok(&r);
    assert!(
        r.out
            .contains("0 files put back (0 bytes), 2 already in R2"),
        "{}",
        r.out
    );
    assert!(puts(&fake, skip).is_empty());
    assert_eq!(object_calls(&fake, skip).len(), 2);
    assert!(
        r.out
            .contains("media/a/a.png: already in R2 and identical."),
        "{}",
        r.out
    );
}

#[test]
fn a_different_object_in_r2_is_a_conflict_and_never_overwritten() {
    let (fake, dir) = backed_up();
    put_object(&fake, "media/a/a.png", "BBBBBB", None);
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out
            .contains("error [restore.media_conflict]: media/a/a.png:"),
        "{}",
        r.out
    );
    assert!(r.out.contains("(6 bytes, SHA-256 "), "{}", r.out);
    assert!(r.out.contains("the backup's copy: 4 bytes"), "{}", r.out);
    let msg = &r.result.as_ref().unwrap_err().message;
    // A re-run does not fix a conflict: the owner deletes the object or keeps it.
    assert!(
        msg.contains("again retries only the Cloudflare errors"),
        "{msg}"
    );
    assert!(
        msg.contains("(bucket plumblog-media) that differs from the backup: delete it"),
        "{msg}"
    );
    assert_eq!(r2(&fake, "media/a/a.png").as_deref(), Some("BBBBBB"));
    // The other key still went back; the conflicting one was never written.
    let p = puts(&fake, skip);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(p[0].ends_with("a-480.webp"), "{p:?}");
    assert!(r.out.contains("1 files put back"), "{}", r.out);
    assert!(r.out.contains("1 conflicts"), "{}", r.out);
}

#[test]
fn an_unsafe_key_is_refused_without_any_call() {
    let (fake, dir) = backed_up();
    row(&fake, 2, "media/../x", 1, &[]);
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out.contains("error [restore.media_key_unsafe]"),
        "{}",
        r.out
    );
    let calls = object_calls(&fake, skip);
    assert!(calls.iter().all(|c| !c.contains("..")), "{calls:?}");
    assert!(r.out.contains("1 failed"), "{}", r.out);
}

#[test]
fn a_local_file_that_differs_from_the_manifest_is_not_uploaded() {
    let (fake, dir) = backed_up();
    // Same size, other bytes: only the hash can tell.
    std::fs::write(media_file(&dir, "media/a/a.png"), "AAAB").unwrap();
    // Another size than the database records.
    std::fs::write(media_file(&dir, "media/a/a-480.webp"), "aaa").unwrap();
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out.contains(
            "error [restore.media_corrupt]: media/a/a.png: the backup's copy cannot be trusted: \
             it is 4 bytes with SHA-256"
        ),
        "{}",
        r.out
    );
    assert!(
        r.out
            .contains("media/a/a-480.webp: the backup's copy cannot be trusted: it is 3 bytes, but the database records 2"),
        "{}",
        r.out
    );
    assert!(object_calls(&fake, skip).is_empty());
    assert!(r.out.contains("2 failed"), "{}", r.out);
    // The plan counts them as failed too.
    let plan = restore(&fake, &dir, false);
    assert!(
        plan.out.contains("0 files (0 bytes) are in the backup and verified; 0 are missing from the backup; 2 failed"),
        "{}",
        plan.out
    );
}

#[test]
fn a_file_the_manifest_does_not_list_is_not_uploaded() {
    let (fake, dir) = backed_up();
    row(&fake, 2, "media/b/b.png", 2, &[]);
    std::fs::create_dir_all(media_file(&dir, "media/b")).unwrap();
    std::fs::write(media_file(&dir, "media/b/b.png"), "BB").unwrap();
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out.contains(
            "media/b/b.png: the backup's copy cannot be trusted: manifest.json does not list it"
        ),
        "{}",
        r.out
    );
    assert!(puts(&fake, skip).iter().all(|p| !p.ends_with("b.png")));
}

#[test]
fn a_file_missing_from_the_backup_is_counted_and_named() {
    let (fake, dir) = backed_up();
    // Added after the backup: the database lists it, the backup folder does not have it.
    row(&fake, 2, "media/new/n.png", 3, &[]);
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out.contains(
            "error [restore.media_missing]: media/new/n.png: the database lists it but the backup folder has no such file."
        ),
        "{}",
        r.out
    );
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(
        msg.contains("1 files the database lists are not in the backup (media/new/n.png)"),
        "{msg}"
    );
    // What the backup has still went back.
    assert_eq!(r2(&fake, "media/a/a.png").as_deref(), Some("AAAA"));
}

#[test]
fn a_token_error_stops_the_run() {
    let (fake, dir) = backed_up();
    fake.fail_on("/objects/media/a/a.png", Failure::Status(403));
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::PermissionMissing);
    // Nothing after the refused object is tried.
    assert_eq!(object_calls(&fake, skip).len(), 1);
    assert!(r2(&fake, "media/a/a-480.webp").is_none());
}

#[test]
fn another_api_error_counts_against_the_object_and_the_run_goes_on() {
    let (fake, dir) = backed_up();
    fake.fail_on(
        "PUT /accounts/acc1/r2/buckets/plumblog-media/objects/media/a/a.png",
        Failure::Status(500),
    );
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out
            .contains("error [restore.media_failed]: media/a/a.png"),
        "{}",
        r.out
    );
    assert_eq!(r2(&fake, "media/a/a-480.webp").as_deref(), Some("aa"));
    assert!(
        r.out.contains("1 failed (1 of them on a Cloudflare error)"),
        "{}",
        r.out
    );
    // A re-run finishes the job.
    let again = restore(&fake, &dir, true);
    ok(&again);
    assert!(
        again
            .out
            .contains("1 files put back (4 bytes), 1 already in R2"),
        "{}",
        again.out
    );
}

#[test]
fn a_put_that_reads_back_different_bytes_fails() {
    let (fake, dir) = backed_up();
    fake.state().mangle_puts = true;
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out.contains("media/a/a.png: uploaded, but reading it back does not give the backup's copy (R2 has 5 bytes"),
        "{}",
        r.out
    );
    assert!(r.out.contains("2 failed"), "{}", r.out);
}

#[test]
fn files_no_row_names_are_left_alone_and_counted() {
    let (fake, dir) = set_up();
    media(
        &fake,
        1,
        "media/a/a.png",
        "AAAA",
        &[("media/a/a-480.webp", "aa")],
    );
    media(&fake, 2, "media/c/c.png", "C", &[]);
    ok(&backup(&fake, &dir));
    empty_r2(&fake);
    fake.exec("db-1", "DELETE FROM media WHERE id = 1");
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    ok(&r);
    assert!(
        r.out
            .contains("2 files in the backup are not listed by the database"),
        "{}",
        r.out
    );
    let p = puts(&fake, skip);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(p[0].ends_with("c.png"), "{p:?}");
    assert!(r2(&fake, "media/a/a.png").is_none());
}

#[test]
fn without_a_manifest_the_run_stops_before_any_media_call() {
    let (fake, dir) = set_up();
    media(&fake, 1, "media/a/a.png", "A", &[]);
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaNoBackup);
    assert!(object_calls(&fake, skip).is_empty());
    // Not even the media query: the manifest is read first.
    assert!(
        fake.requests()[skip..]
            .iter()
            .all(|q| !q.body.contains("FROM media"))
    );
}

#[test]
fn from_names_an_absolute_folder_and_a_held_lock_stops_the_run() {
    let (fake, dir) = backed_up();
    let elsewhere = TempDir::new();
    std::fs::rename(dir.0.join("backups"), elsewhere.0.join("b")).unwrap();
    let opts = Options {
        from: Some(elsewhere.0.join("b")),
        yes: true,
    };
    ok(&restore_with(&fake, &dir, &opts));
    assert_eq!(r2(&fake, "media/a/a.png").as_deref(), Some("AAAA"));
    let _holder = crate::HeldLock::start(&dir.0);
    assert_eq!(code(&restore_with(&fake, &dir, &opts)), Code::DeployLocked);
}

#[test]
fn a_site_that_is_not_set_up_is_refused_before_any_call() {
    let fake = Fake::start(crate::setup::site(crate::setup::ALL));
    let dir = TempDir::new();
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::NotSetUp);
    assert!(fake.requests().is_empty());
}

#[test]
fn two_rows_naming_one_key_restore_it_once_and_a_disagreement_is_reported() {
    let (fake, dir) = backed_up();
    // Another row names the same variant, same size and type: handled once, silently.
    row(&fake, 2, "media/b/b.png", 1, &[("media/a/a-480.webp", 2)]);
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    assert!(!r.out.contains("two media rows name it"), "{}", r.out);
    assert_eq!(puts(&fake, skip).len(), 2);
    assert_eq!(
        object_calls(&fake, skip)
            .iter()
            .filter(|c| c.ends_with("a-480.webp"))
            .count(),
        3
    );
    // A third row gives it another size: one of them is wrong, so it is reported.
    row(&fake, 3, "media/c/c.png", 1, &[("media/a/a-480.webp", 9)]);
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out.contains(
            "error [restore.media_failed]: media/a/a-480.webp: two media rows name it, one with 2 \
             bytes (image/webp), the other with 9 bytes (image/webp)"
        ),
        "{}",
        r.out
    );
}

#[test]
fn a_key_without_a_content_type_fails_already_in_the_plan() {
    let (fake, dir) = set_up();
    fake.exec(
        "db-1",
        "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, created_at) \
         VALUES (1, 'media/m/m.png', 'image/png', 1, 10, 10, \
         '[{\"key\": \"media/m/m-480.webp\", \"bytes\": 2}]', 1)",
    );
    put_object(&fake, "media/m/m.png", "M", None);
    put_object(&fake, "media/m/m-480.webp", "mm", None);
    ok(&backup(&fake, &dir));
    empty_r2(&fake);
    let skip = fake.requests().len();
    let plan = restore(&fake, &dir, false);
    assert_eq!(code(&plan), Code::RestoreMediaUnconfirmed);
    assert!(
        plan.out
            .contains("media/m/m-480.webp: the database gives no content type"),
        "{}",
        plan.out
    );
    assert!(
        plan.out
            .contains("1 files (1 bytes) are in the backup and verified; 0 are missing from the backup; 1 failed"),
        "{}",
        plan.out
    );
    assert!(object_calls(&fake, skip).is_empty());
}

#[test]
fn files_of_an_unreadable_row_are_not_called_unlisted() {
    let (fake, dir) = backed_up();
    fake.exec(
        "db-1",
        "UPDATE media SET variants_json = 'nope' WHERE id = 1",
    );
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    assert!(
        r.out
            .contains("error [restore.media_row_invalid]: Media row 1"),
        "{}",
        r.out
    );
    // The original is the unreadable row's; only the variant, whose key the row no longer
    // gives, is counted, with a word that the row may own it.
    assert!(
        r.out.contains(
            "1 files in the backup are not listed by any readable media row (1 rows could not be read"
        ),
        "{}",
        r.out
    );
    assert!(
        !r.out.contains("are not listed by the database"),
        "{}",
        r.out
    );
}

/// A file or video row with its object in R2; width and height hold the 1 x 1 sentinel.
fn file_row(fake: &Fake, id: i64, key: &str, kind: &str, mime: &str, body: &str) {
    fake.exec(
        "db-1",
        &format!(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, kind, created_at) \
             VALUES ({id}, '{key}', '{mime}', {}, 1, 1, '[]', '{kind}', 1)",
            body.len()
        ),
    );
    put_object(fake, key, body, None);
}

#[test]
fn a_pdf_and_an_mp4_survive_backup_and_restore_byte_for_byte() {
    let (fake, dir) = set_up();
    // Bodies hold NULs, newlines and high-ish text so a text or size shortcut would show.
    let pdf = "%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n%%EOF\n\0\0end";
    let mp4 = "\0\0\0\x18ftypisom\0\0\x02\0isomiso2mp41\0\0\0\x08free\0\0moov-data";
    file_row(&fake, 1, "media/f/doc.pdf", "file", "application/pdf", pdf);
    file_row(&fake, 2, "media/v/clip.mp4", "video", "video/mp4", mp4);
    ok(&backup(&fake, &dir));
    // The copy on disk is exactly what was in R2.
    assert_eq!(
        std::fs::read(media_file(&dir, "media/f/doc.pdf")).unwrap(),
        pdf.as_bytes()
    );
    assert_eq!(
        std::fs::read(media_file(&dir, "media/v/clip.mp4")).unwrap(),
        mp4.as_bytes()
    );
    empty_r2(&fake);
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    ok(&r);
    assert_eq!(r2(&fake, "media/f/doc.pdf").as_deref(), Some(pdf));
    assert_eq!(r2(&fake, "media/v/clip.mp4").as_deref(), Some(mp4));
    // Each is put back with the row's own content type, not an image one.
    let types: Vec<String> = fake.requests()[skip..]
        .iter()
        .filter(|r| r.method == "PUT")
        .map(|r| r.header("content-type").unwrap_or("").to_string())
        .collect();
    assert_eq!(types, ["application/pdf", "video/mp4"]);
}

#[test]
fn a_file_past_the_old_cap_goes_back_to_r2_byte_for_byte() {
    let (fake, dir) = set_up();
    let body = crate::backup::big_body(25 * 1024 * 1024);
    row(&fake, 1, "media/v/big.mp4", body.len(), &[]);
    put_object(&fake, "media/v/big.mp4", &body, None);
    ok(&backup(&fake, &dir));
    empty_r2(&fake);
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    ok(&r);
    let back = r2(&fake, "media/v/big.mp4").unwrap();
    assert_eq!(back.len(), body.len());
    assert_eq!(sha_hex(back.as_bytes()), sha_hex(body.as_bytes()));
    // The body went up with its size, not chunked.
    let put = fake.requests()[skip..]
        .iter()
        .find(|q| q.method == "PUT" && q.path.contains("/objects/"))
        .cloned()
        .unwrap();
    assert_eq!(
        put.header("content-length"),
        Some(body.len().to_string().as_str())
    );
    // A re-run reads R2's copy back by hash and writes nothing.
    let again = restore(&fake, &dir, true);
    ok(&again);
    assert!(again.out.contains("1 already in R2"), "{}", again.out);
}

#[test]
fn an_api_refusal_of_a_big_put_names_the_object_and_the_status() {
    let (fake, dir) = backed_up();
    fake.fail_on(
        "PUT /accounts/acc1/r2/buckets/plumblog-media/objects/media/a/a.png",
        Failure::Status(413),
    );
    let r = restore(&fake, &dir, true);
    assert_eq!(code(&r), Code::RestoreMediaIncomplete);
    let line = r
        .out
        .lines()
        .find(|l| l.contains("restore.media_failed") && l.contains("media/a/a.png"))
        .unwrap_or_else(|| panic!("{}", r.out));
    assert!(line.contains("413"), "{line}");
}
