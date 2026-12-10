//! `blog backup key new|push` and an encrypted `blog backup` (decision
//! 2026-12-11-encrypted-backups): the private key written once, private, never over a file and
//! never inside backups/; the public key in site.local.toml and on the site; the dump sealed.

use super::{backup, code, load, ok, set_up};
use crate::fake_cf::Fake;
use crate::{GOOD, TempDir, client};
use plumblog_cli::backup::key::{new_key, push};
use plumblog_cli::migrations;
use plumblog_cli::seal::{PublicKey, SecretKey, is_sealed, open};
use plumblog_cli::setup::{Context, Failure};
use plumblog_cli::state;
use plumblog_cli::text::{Code, Text};

fn cx_run<T>(dir: &TempDir, f: impl FnOnce(&Context, &mut Vec<u8>) -> T) -> (T, String) {
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: 1_790_000_000_000,
        text: &text,
    };
    let mut buf = Vec::new();
    let r = f(&cx, &mut buf);
    (r, String::from_utf8(buf).unwrap())
}

fn make_key(dir: &TempDir, file: &str) -> (Result<(), Failure>, String) {
    cx_run(dir, |cx, out| new_key(std::path::Path::new(file), cx, out))
}

fn push_key(fake: &Fake, dir: &TempDir) -> (Result<(), Failure>, String) {
    let mut c = client(fake, GOOD);
    cx_run(dir, |cx, out| push(&mut c, None, cx, out))
}

fn site_setting(fake: &Fake) -> Option<String> {
    fake.sql(
        "db-1",
        "SELECT value_json FROM settings WHERE key = 'backup_recipient'",
    )
    .first()
    .and_then(|r| r["value_json"].as_str().map(str::to_string))
}

#[test]
fn a_new_key_is_written_once_privately_and_its_public_half_kept() {
    let (_fake, dir) = set_up();
    let (r, _) = make_key(&dir, "keys/owner.key");
    let err = r.unwrap_err();
    assert_eq!(
        err.code,
        Code::BackupKeyUnwritable,
        "a missing folder: {}",
        err.message
    );

    let (r, out2) = make_key(&dir, "owner.key");
    r.unwrap();
    let text = std::fs::read_to_string(dir.0.join("owner.key")).unwrap();
    let secret = SecretKey::parse(&text).unwrap();
    let public = load(&dir).backup_recipient.unwrap();
    assert_eq!(PublicKey::parse(&public), Some(secret.public()));
    assert!(
        out2.contains(&public) && out2.contains("unreadable for good"),
        "{out2}"
    );
    assert!(
        !out2.contains(text.trim()),
        "the private key is never printed"
    );
    assert!(
        !std::fs::read_to_string(state::path(&dir.0))
            .unwrap()
            .contains(text.trim())
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.0.join("owner.key"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // Never over a file, never inside backups/ (however the path is written).
    let (r, _) = make_key(&dir, "owner.key");
    assert_eq!(r.unwrap_err().code, Code::BackupKeyExists);
    assert_eq!(
        std::fs::read_to_string(dir.0.join("owner.key")).unwrap(),
        text
    );
    for inside in ["backups/k.key", "./x/../backups/k.key"] {
        let (r, _) = make_key(&dir, inside);
        assert_eq!(r.unwrap_err().code, Code::BackupKeyInBackups, "{inside}");
    }
    assert_eq!(
        load(&dir).backup_recipient.unwrap(),
        public,
        "a refused run changes nothing"
    );
}

#[test]
fn push_puts_the_public_key_on_the_site_and_backup_seals_the_dump() {
    let (fake, dir) = set_up();
    // Before any key: push refuses, backup says the dump is plain and how to encrypt.
    let (r, _) = push_key(&fake, &dir);
    assert_eq!(r.unwrap_err().code, Code::BackupKeyNone);
    let plain = backup(&fake, &dir);
    ok(&plain);
    assert!(
        plain.out.contains("not encrypted") && plain.out.contains("blog backup key new"),
        "{}",
        plain.out
    );

    make_key(&dir, "owner.key").0.unwrap();
    let secret =
        SecretKey::parse(&std::fs::read_to_string(dir.0.join("owner.key")).unwrap()).unwrap();
    let (r, out) = push_key(&fake, &dir);
    r.unwrap();
    assert!(out.contains(&secret.public().fingerprint()), "{out}");
    let stored: String = serde_json::from_str(&site_setting(&fake).unwrap()).unwrap();
    assert_eq!(stored, secret.public().text());

    let r = super::again(&fake, &dir, 5);
    ok(&r);
    assert!(r.out.contains("encrypted for backup key"), "{}", r.out);
    let file = dir.0.join("backups/20260921T141325Z-plumblog.sql.enc");
    let bytes = std::fs::read(&file).unwrap();
    assert!(is_sealed(&bytes));
    let text = String::from_utf8(open(&bytes, &secret).unwrap()).unwrap();
    assert!(text.contains("\nCREATE TABLE posts (") && text.ends_with("-- end of plumblog dump\n"));
    assert!(
        !text.contains("backup_recipient"),
        "the key belongs to the live site: a copy never carries it"
    );
    assert!(!dir.0.join("backups/20260921T141325Z-plumblog.sql").exists());
}

#[test]
fn a_broken_key_in_the_state_stops_the_backup_before_any_file() {
    let (fake, dir) = set_up();
    state::update(&dir.0, &[], |s| {
        s.backup_recipient = Some("plumblog-backup-public-1:xx".into());
    })
    .unwrap();
    let r = backup(&fake, &dir);
    assert_eq!(code(&r), Code::BackupKeyInvalid, "{}", r.out);
    assert!(
        !dir.0.join("backups").exists()
            || std::fs::read_dir(dir.0.join("backups"))
                .unwrap()
                .next()
                .is_none()
    );
}
