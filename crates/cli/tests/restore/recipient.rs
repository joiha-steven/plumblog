//! The backup key a site encrypts its copies for (`settings.backup_recipient`) belongs to the
//! live site, not to a copy: a restore never takes it from the dump and never deletes it, so an
//! older copy cannot swap in a rotated-out key, nor a plain copy turn encryption off.

use super::{DB, ok, opts, put, restore_with, save_backup, set_up, setting};
use crate::fake_cf::Fake;
use plumblog_cli::migrations;

const KEY: &str = "backup_recipient";
const OLD: &str = "plumblog-backup-public-1:old-key-from-the-copy";
const LIVE: &str = "plumblog-backup-public-1:live-key-set-after-the-copy";

fn set(fake: &Fake, value: Option<&str>) {
    fake.exec(DB, &format!("DELETE FROM settings WHERE key = '{KEY}'"));
    if let Some(v) = value {
        put(fake, KEY, v);
    }
}

fn quoted(v: &str) -> String {
    format!("\"{v}\"")
}

#[test]
fn an_older_copy_never_brings_back_a_rotated_key() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    set(&fake, Some(OLD));
    put(&fake, "only_in_backup", "b");
    let text = save_backup(&fake, &dir);
    assert!(
        text.contains(OLD),
        "the copy holds the old key, as a pre-fix dump does"
    );
    set(&fake, Some(LIVE));
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    ok(&r);
    assert_eq!(setting(&fake, "only_in_backup").as_deref(), Some("\"b\""));
    assert_eq!(setting(&fake, KEY), Some(quoted(LIVE)));
}

#[test]
fn a_copy_with_a_key_never_turns_encryption_on() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    set(&fake, Some(OLD));
    save_backup(&fake, &dir);
    set(&fake, None);
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    ok(&r);
    assert_eq!(setting(&fake, KEY), None);
}

#[test]
fn a_plain_copy_never_removes_the_live_key() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let text = save_backup(&fake, &dir);
    assert!(!text.contains(KEY), "a copy made before any key");
    set(&fake, Some(LIVE));
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    ok(&r);
    assert_eq!(setting(&fake, KEY), Some(quoted(LIVE)));
    // Twice: the restore keeps the row as it is, it does not add one.
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    ok(&r);
    let n = fake.sql(
        DB,
        &format!("SELECT count(*) AS n FROM settings WHERE key = '{KEY}'"),
    );
    assert_eq!(n[0]["n"], 1);
}
