//! Two-step sign-in after a restore: recovery codes are gone, so the run names every user who
//! still has two-step on; another site's backup holds secrets sealed under that site's
//! `WEBHOOK_KEY`, which no backup carries, so two-step is turned off for everyone, and said.

use super::*;

/// The owner with two-step on, `wanda` with it on, `zed` mid-setup (no code confirmed yet).
fn add_two_step(fake: &Fake) {
    add_credentials(fake);
    fake.exec(
        DB,
        "INSERT INTO users (id, login, slug, display_name, role, password_hash, created_at, \
           updated_at) VALUES (2, 'wanda', 'wanda', 'Wanda', 'writer', 'h2', 1, 1), \
           (3, 'zed', 'zed', 'Zed', 'writer', 'h3', 1, 1); \
         INSERT INTO two_step (user_id, secret_sealed, enabled_at, last_step, created_at) \
           VALUES (1, 'v1:n:s', 5, 7, 1), (2, 'v1:n:t', 6, 0, 1), (3, 'v1:n:u', NULL, 0, 1); \
         INSERT INTO two_step_recovery (user_id, code_hash) VALUES (1, 'rc1'), (2, 'rc2');",
    );
}

fn other_site(fake: &Fake, dir: &TempDir, bundle: &Path) -> Ran {
    let ours = setting(fake, "site_id").unwrap();
    let text = save_backup(fake, dir);
    write_file(
        dir,
        &text.replace(&ours, "\"0123456789abcdef0123456789abcdef\""),
    );
    let o = Options {
        allow_other_site: true,
        ..opts(bundle, true)
    };
    restore_with(fake, dir, &o)
}

/// This site's own backup: same key, so two-step stays on; each user with it on (not one
/// mid-setup) is named with the command that lets them in without a code.
#[test]
fn a_restore_names_each_user_with_two_step_on_and_the_way_in() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    add_two_step(&fake);
    save_backup(&fake, &dir);
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    ok(&r);
    assert_eq!(count(&fake, "two_step"), 3);
    assert_eq!(count(&fake, "two_step_recovery"), 0);
    for login in ["owner", "wanda"] {
        assert!(
            r.out.contains(&format!(
                "{login} has two-step sign-in on and no recovery codes"
            )),
            "{}",
            r.out
        );
        assert!(
            r.out
                .contains(&format!("`blog admin two-step-off --login {login}`")),
            "{}",
            r.out
        );
    }
    assert!(!r.out.contains("--login zed"), "{}", r.out);
    assert!(!r.out.contains("is now off"), "{}", r.out);
}

/// Nobody with two-step on: no such line.
#[test]
fn a_restore_without_two_step_users_says_nothing_of_it() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    add_credentials(&fake);
    save_backup(&fake, &dir);
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    ok(&r);
    assert!(!r.out.contains("two-step-off"), "{}", r.out);
    assert!(!r.out.contains("is now off"), "{}", r.out);
}

/// Another site's backup: its sealed secrets cannot open here, so every two-step row goes in
/// the same import (never a moment with an unopenable secret and no recovery code), and each
/// user who had it on is named.
#[test]
fn another_sites_backup_turns_two_step_off_and_names_each_user() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    add_two_step(&fake);
    let r = other_site(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(count(&fake, "two_step"), 0);
    assert_eq!(count(&fake, "two_step_recovery"), 0);
    for login in ["owner", "wanda"] {
        assert!(
            r.out
                .contains(&format!("Two-step sign-in is now off for {login}:")),
            "{}",
            r.out
        );
    }
    assert!(!r.out.contains("off for zed"), "{}", r.out);
    assert!(!r.out.contains("two-step-off --login"), "{}", r.out);
    // The deletes are the import's own, not lost rows.
    assert!(r.out.contains("Checked: all "), "{}", r.out);
    let upload = fake
        .requests()
        .into_iter()
        .find(|q| q.method == "PUT" && q.path.starts_with("/__upload/"))
        .expect("an upload");
    assert!(
        upload.body.contains("DELETE FROM two_step;"),
        "in the import"
    );
}

/// Another site's backup with no two-step user: nothing is named.
#[test]
fn another_sites_backup_without_two_step_users_names_nobody() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    add_credentials(&fake);
    let r = other_site(&fake, &dir, &bundle);
    ok(&r);
    assert!(!r.out.contains("is now off"), "{}", r.out);
}

/// Only another site's backup deletes `two_step` rows: when the reset's log row cannot be
/// read, a same-site restore that lost them is still a mismatch, not a warning.
#[test]
fn a_same_site_restore_that_lost_two_step_rows_is_a_mismatch() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    add_two_step(&fake);
    save_backup(&fake, &dir);
    fake.fail_body(
        "SELECT detail FROM system_log WHERE request_id",
        Failure::Status(400),
    );
    fake.state().after_import = Some("DELETE FROM two_step".into());
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    assert_eq!(code(&r), Code::RestoreCountMismatch, "{}", r.out);
    assert!(message(&r).contains("two_step 3 -> 0"), "{}", message(&r));
}

/// Another site's backup whose two-step log row cannot be read: still says two-step is off
/// for everyone, with the reason.
#[test]
fn another_sites_backup_with_an_unreadable_log_says_two_step_is_off_and_why() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    add_two_step(&fake);
    // One failure per read: the reset counts', then the two-step list's.
    for _ in 0..2 {
        fake.fail_body(
            "SELECT detail FROM system_log WHERE request_id",
            Failure::Status(400),
        );
    }
    let r = other_site(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(count(&fake, "two_step"), 0);
    let line = r
        .out
        .lines()
        .find(|l| l.contains("now off for every user"))
        .unwrap_or_else(|| panic!("{}", r.out));
    assert!(line.contains("400"), "{line}");
}
