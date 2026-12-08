//! Installed packages' R2 objects (`packages/`) through `blog backup` and `blog restore
//! --media`: a round trip, a key the site already has, and a backup that lacks what D1 names.

use super::{GOOD, TempDir, client};
use crate::backup::{BUCKET, Ran, backup, media, ok, put_object, set_up, sha_hex};
use crate::fake_cf::Fake;
use plumblog_cli::backup::{self as blog_backup, Options as BackupOptions};
use plumblog_cli::migrations;
use plumblog_cli::restore::media::{Options, run};
use plumblog_cli::setup::Context;
use plumblog_cli::text::Text;
use std::path::PathBuf;

const H16: &str = "0123456789abcdef";
const DOC: &str = "packages/theme/steven/paper/1.0.0-0123456789abcdef.json";
const FONT: &str = "font bytes";
const CSS: &str = "body{}";

fn blob(body: &str) -> String {
    format!("packages/blobs/{}", sha_hex(body.as_bytes()))
}

/// An installed, active theme: its document listing two blobs, both blobs, and the D1 rows.
fn installed(fake: &Fake) {
    let doc = format!(
        r#"{{"id":"steven/paper","api":1,"name":"paper","version":"1.0.0","hash":"{H16}{}","files":{{}},"assets":{{"fonts/a.woff2":"{}","x.css":"{}"}}}}"#,
        "0".repeat(48),
        sha_hex(FONT.as_bytes()),
        sha_hex(CSS.as_bytes()),
    );
    put_object(fake, DOC, &doc, None);
    put_object(fake, &blob(FONT), FONT, None);
    put_object(fake, &blob(CSS), CSS, None);
    fake.exec(
        "db-1",
        &format!(
            "INSERT INTO packages (kind, id, version, hash, status, installed_at) \
             VALUES ('theme', 'steven/paper', '1.0.0', '{H16}{}', 'active', 1); \
             UPDATE site SET theme_package = 'steven/paper@1.0.0#{H16}';",
            "0".repeat(48)
        ),
    );
}

fn restore(fake: &Fake, dir: &TempDir, yes: bool) -> Ran {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: 1_790_000_100_000,
        text: &text,
    };
    let mut buf = Vec::new();
    let result = run(&mut c, None, &Options { from: None, yes }, &cx, &mut buf);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    }
}

fn r2(fake: &Fake, key: &str) -> Option<String> {
    fake.state()
        .objects
        .get(&format!("{BUCKET}/{key}"))
        .map(|o| o.body.clone())
}

fn file(dir: &TempDir, key: &str) -> PathBuf {
    dir.0
        .join("backups/packages")
        .join(key.strip_prefix("packages/").unwrap())
}

/// A second backup, a minute later (the export file is named by the second).
fn backup_again(fake: &Fake, dir: &TempDir) -> Ran {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: 1_790_000_060_000,
        text: &text,
    };
    let mut buf = Vec::new();
    let result = blog_backup::run(&mut c, None, &BackupOptions::default(), &cx, &mut buf);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    }
}

fn puts(fake: &Fake, skip: usize) -> Vec<String> {
    fake.requests()[skip..]
        .iter()
        .filter(|r| r.method == "PUT" && r.path.contains("/objects/"))
        .map(|r| r.path.clone())
        .collect()
}

#[test]
fn a_theme_and_its_blobs_round_trip_with_the_database() {
    let (fake, dir) = set_up();
    media(&fake, 1, "media/a/a.png", "AAAA", &[]);
    installed(&fake);
    let doc = r2(&fake, DOC).unwrap();
    let r = backup(&fake, &dir);
    ok(&r);
    assert!(
        r.out.contains("Installed themes and plugins: 3 files"),
        "{}",
        r.out
    );
    assert!(!r.out.contains("Warning"), "{}", r.out);
    for (k, body) in [(DOC, doc.as_str()), (&blob(FONT), FONT), (&blob(CSS), CSS)] {
        assert_eq!(std::fs::read_to_string(file(&dir, k)).unwrap(), body, "{k}");
    }
    // The D1 side travels in the dump: the column and the row.
    let dump = std::fs::read_dir(dir.0.join("backups"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "sql"))
        .unwrap();
    let sql = std::fs::read_to_string(dump).unwrap();
    assert!(sql.contains(&format!("steven/paper@1.0.0#{H16}")), "{sql}");
    assert!(sql.contains("INSERT INTO \"packages\"") || sql.contains("INSERT INTO packages"));
    // A second run downloads nothing.
    let skip = fake.requests().len();
    ok(&backup_again(&fake, &dir));
    assert!(
        !fake.requests()[skip..]
            .iter()
            .any(|r| r.method == "GET" && r.path.contains("/objects/packages")),
        "re-downloaded a verified package file"
    );

    fake.state().objects.clear();
    // Without --yes: the plan only, no R2 call.
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, false);
    assert!(r.out.contains("3 files"), "{}", r.out);
    assert!(puts(&fake, skip).is_empty());
    let r = restore(&fake, &dir, true);
    ok(&r);
    assert!(r.out.contains("put back 3 files, skipped 0"), "{}", r.out);
    assert!(!r.out.contains("Warning"), "{}", r.out);
    assert_eq!(r2(&fake, DOC).as_deref(), Some(doc.as_str()));
    assert_eq!(r2(&fake, &blob(FONT)).as_deref(), Some(FONT));
    assert_eq!(r2(&fake, &blob(CSS)).as_deref(), Some(CSS));
    // A re-run puts nothing.
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    ok(&r);
    assert!(r.out.contains("put back 0 files, skipped 3"), "{}", r.out);
    assert!(puts(&fake, skip).is_empty());
}

#[test]
fn a_blob_the_site_already_has_is_skipped_and_counted() {
    let (fake, dir) = set_up();
    installed(&fake);
    ok(&backup(&fake, &dir));
    fake.state().objects.clear();
    put_object(&fake, &blob(FONT), FONT, None);
    let skip = fake.requests().len();
    let r = restore(&fake, &dir, true);
    ok(&r);
    assert!(r.out.contains("put back 2 files, skipped 1"), "{}", r.out);
    let put = puts(&fake, skip);
    assert_eq!(put.len(), 2, "{put:?}");
    assert!(put.iter().all(|p| !p.ends_with(&sha_hex(FONT.as_bytes()))));
}

#[test]
fn a_backup_missing_a_blob_still_restores_with_a_warning() {
    let (fake, dir) = set_up();
    installed(&fake);
    fake.state()
        .objects
        .remove(&format!("{BUCKET}/{}", blob(CSS)));
    let r = backup(&fake, &dir);
    ok(&r);
    assert!(
        r.out.contains("Warning: 1 files") && r.out.contains(&blob(CSS)),
        "{}",
        r.out
    );
    fake.state().objects.clear();
    let r = restore(&fake, &dir, true);
    ok(&r);
    assert!(r.out.contains("put back 2 files"), "{}", r.out);
    let warn = r.out.lines().find(|l| l.starts_with("Warning")).unwrap();
    assert!(warn.contains(&blob(CSS)) && !warn.contains(DOC), "{warn}");
}

#[test]
fn a_backup_missing_the_document_still_restores_with_a_warning() {
    let (fake, dir) = set_up();
    installed(&fake);
    fake.state().objects.remove(&format!("{BUCKET}/{DOC}"));
    ok(&backup(&fake, &dir));
    fake.state().objects.clear();
    let r = restore(&fake, &dir, true);
    ok(&r);
    let warn = r.out.lines().find(|l| l.starts_with("Warning")).unwrap();
    assert!(warn.contains(DOC), "{warn}");
}

#[test]
fn a_damaged_blob_in_the_backup_is_not_uploaded() {
    let (fake, dir) = set_up();
    installed(&fake);
    ok(&backup(&fake, &dir));
    std::fs::write(file(&dir, &blob(FONT)), "changed").unwrap();
    fake.state().objects.clear();
    let r = restore(&fake, &dir, true);
    assert!(r.result.is_err(), "{}", r.out);
    assert!(r2(&fake, &blob(FONT)).is_none());
    assert!(r.out.contains(&blob(FONT)), "{}", r.out);
}
