//! `blog admin two-step-off`, and the two-step part of `blog admin reset`, against the fake
//! API with the real migrations in SQLite: refusals change nothing, `--yes` clears only the
//! named user's two-step in one request, and the reset clears the owner's after the password.

use super::{DB, NOW, Ran, code, en, ok, reset, set_up, snapshot, yes};
use super::{GOOD, TempDir, client};
use crate::fake_cf::Fake;
use plumblog_cli::admin_two_step::{self, DELETES, Options};
use plumblog_cli::migrations;
use plumblog_cli::setup::Context;
use plumblog_cli::state;
use plumblog_cli::text::Code;
use serde_json::Value;

/// Steven (owner, id 1) has two-step on, wanda (writer, id 2) too; both have recovery codes
/// and a sign-in waiting for its code.
fn with_two_step() -> (Fake, TempDir) {
    let (fake, dir) = set_up();
    fake.exec(
        DB,
        "INSERT INTO two_step (user_id, secret_sealed, enabled_at, last_step, created_at) VALUES \
         (1, 'sealed-1', 5, 0, 1), (2, 'sealed-2', 5, 0, 1);
         INSERT INTO two_step_recovery (user_id, code_hash) VALUES (1, 'r1'), (1, 'r1b'), (2, 'r2');
         INSERT INTO two_step_challenges (challenge_hash, user_id, proof, tries, expires_at) \
         VALUES ('c1', 1, 'p', 0, 9999999999999), ('c2', 2, 'p', 0, 9999999999999);",
    );
    (fake, dir)
}

/// The parent snapshot plus every two-step row.
fn all_rows(fake: &Fake) -> String {
    let mut out = snapshot(fake);
    for sql in [
        "SELECT user_id, secret_sealed, enabled_at FROM two_step ORDER BY user_id",
        "SELECT user_id, code_hash FROM two_step_recovery ORDER BY code_hash",
        "SELECT user_id, challenge_hash FROM two_step_challenges ORDER BY challenge_hash",
    ] {
        out.push_str(&serde_json::to_string(&fake.sql(DB, sql)).unwrap());
        out.push('\n');
    }
    out
}

/// Two-step rows of one user, all three tables together.
fn rows_of(fake: &Fake, user: i64) -> i64 {
    fake.count(
        DB,
        &format!(
            "SELECT (SELECT count(*) FROM two_step WHERE user_id = {user}) + \
             (SELECT count(*) FROM two_step_recovery WHERE user_id = {user}) + \
             (SELECT count(*) FROM two_step_challenges WHERE user_id = {user})"
        ),
    )
}

fn off(fake: &Fake, dir: &TempDir, login: &str, yes: bool) -> Ran {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = en();
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let mut buf = Vec::new();
    let opts = Options {
        login: login.to_string(),
        yes,
    };
    let result = admin_two_step::run(&mut c, None, &opts, &cx, &mut buf);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    }
}

/// Every D1 batch (write) sent after request `from` (setup writes some), as `(sql, params)`
/// lists.
fn batches(fake: &Fake, from: usize) -> Vec<Vec<(String, Vec<Value>)>> {
    fake.requests()[from..]
        .iter()
        .filter(|r| r.path.ends_with("/query") || r.path.ends_with("/raw"))
        .filter_map(|r| serde_json::from_str::<Value>(&r.body).ok())
        .filter_map(|b| b["batch"].as_array().cloned())
        .map(|b| {
            b.iter()
                .map(|s| {
                    (
                        s["sql"].as_str().unwrap().to_string(),
                        s["params"].as_array().cloned().unwrap_or_default(),
                    )
                })
                .collect()
        })
        .collect()
}

#[test]
fn two_step_off_refuses_a_foreign_site() {
    let (fake, dir) = with_two_step();
    let from = fake.requests().len();
    let before = all_rows(&fake);
    state::update(&dir.0, &[], |s| {
        s.script_marker = Some("someone-else".into());
    })
    .unwrap();
    let r = off(&fake, &dir, "wanda", true);
    assert_eq!(code(&r), Code::AdminResetForeign);
    assert_eq!(all_rows(&fake), before);
    assert!(batches(&fake, from).is_empty(), "no write was sent");
}

#[test]
fn two_step_off_refuses_an_unknown_login() {
    let (fake, dir) = with_two_step();
    let from = fake.requests().len();
    let before = all_rows(&fake);
    let r = off(&fake, &dir, "nobody", true);
    assert_eq!(code(&r), Code::AdminTwoStepOffNoUser);
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(msg.contains("nobody"), "{msg}");
    assert_eq!(all_rows(&fake), before);
    assert!(batches(&fake, from).is_empty());
}

#[test]
fn two_step_off_without_yes_prints_the_state_and_changes_nothing() {
    let (fake, dir) = with_two_step();
    let from = fake.requests().len();
    // wanda is disabled: still found. Olga started setup and never finished it.
    fake.exec(
        DB,
        "UPDATE users SET disabled_at = 1 WHERE id = 2;
         INSERT INTO users (id, login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES (3, 'olga', 'olga', 'Olga', 'writer', 'pw', 1, 1);
         INSERT INTO two_step (user_id, secret_sealed, enabled_at, last_step, created_at) \
         VALUES (3, 'sealed-3', NULL, 0, 1);
         INSERT INTO users (id, login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES (4, 'pia', 'pia', 'Pia', 'writer', 'pw', 1, 1);",
    );
    let before = all_rows(&fake);
    for (login, line) in [
        ("WANDA", "Two-step sign-in for wanda: on."),
        (
            "olga",
            "Two-step sign-in for olga: set up but never confirmed",
        ),
        ("pia", "Two-step sign-in for pia: off."),
    ] {
        let r = off(&fake, &dir, login, false);
        assert_eq!(code(&r), Code::AdminTwoStepOffUnconfirmed, "{login}");
        assert!(r.out.contains(line), "{login}: {}", r.out);
        assert_eq!(r.out.contains("With --yes"), login != "pia", "{}", r.out);
    }
    assert_eq!(all_rows(&fake), before);
    assert!(batches(&fake, from).is_empty());
}

#[test]
fn two_step_off_sends_the_three_deletes_and_the_log_row_for_that_user_only() {
    let (fake, dir) = with_two_step();
    let from = fake.requests().len();
    let r = off(&fake, &dir, "Wanda", true);
    ok(&r);
    assert!(
        r.out.contains("Done: two-step sign-in is off for wanda"),
        "{}",
        r.out
    );
    let sent = batches(&fake, from);
    assert_eq!(sent.len(), 1, "one request: {sent:?}");
    let sqls: Vec<&str> = sent[0].iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(&sqls[..3], &DELETES[..]);
    assert_eq!(sqls.len(), 4, "{sqls:?}");
    assert!(sqls[3].starts_with("INSERT INTO system_log"), "{}", sqls[3]);
    for (_, params) in &sent[0][..3] {
        assert_eq!(params, &[Value::from("2")]);
    }
    assert_eq!(rows_of(&fake, 2), 0, "wanda's two-step is gone");
    assert_eq!(rows_of(&fake, 1), 4, "Steven's is untouched");

    let logs = fake.sql(
        DB,
        "SELECT kind, actor_id, error_code, detail FROM system_log \
         WHERE kind = 'auth.two_step_changed'",
    );
    assert_eq!(logs.len(), 1);
    assert!(logs[0]["actor_id"].is_null() && logs[0]["error_code"].is_null());
    let detail = logs[0]["detail"].as_str().unwrap();
    assert_eq!(detail, "two-step\nuser\t2\naction\tcleared\nvia\tcli");

    // Again: nothing left, so nothing sent and nothing logged.
    let r = off(&fake, &dir, "wanda", true);
    ok(&r);
    assert!(r.out.contains("Nothing needed clearing"), "{}", r.out);
    assert_eq!(batches(&fake, from).len(), 1);
}

#[test]
fn two_step_off_with_nothing_to_clear_exits_ok_and_logs_nothing() {
    let (fake, dir) = set_up();
    let from = fake.requests().len();
    let before = all_rows(&fake);
    let r = off(&fake, &dir, "wanda", true);
    ok(&r);
    assert!(
        r.out
            .contains("Nothing needed clearing: wanda has no two-step sign-in."),
        "{}",
        r.out
    );
    assert_eq!(all_rows(&fake), before);
    assert!(batches(&fake, from).is_empty());
}

#[test]
fn reset_clears_the_owner_two_step_after_the_password() {
    let (fake, dir) = with_two_step();
    let from = fake.requests().len();
    let plan = reset(&fake, &dir, &super::Options::default());
    assert!(
        plan.out.contains("Two-step sign-in for Steven: on.")
            && plan.out.contains("two-step sign-in is turned off too"),
        "{}",
        plan.out
    );
    ok(&reset(&fake, &dir, &yes()));
    let sent = batches(&fake, from);
    assert_eq!(sent.len(), 1);
    let sqls: Vec<&str> = sent[0].iter().map(|(s, _)| s.as_str()).collect();
    let at = |sql: &str| sqls.iter().position(|s| *s == sql).unwrap();
    let password = at("UPDATE users SET password_hash = NULL, updated_at = ? WHERE id = ?");
    let sessions = at("DELETE FROM sessions WHERE user_id = ?");
    let first = at(DELETES[0]);
    assert!(password < first && sessions < first, "{sqls:?}");
    assert_eq!(&sqls[first..first + 3], &DELETES[..], "together, in order");
    for (_, params) in &sent[0][first..first + 3] {
        assert_eq!(params, &[Value::from("1")]);
    }
    assert_eq!(rows_of(&fake, 1), 0, "Steven's two-step is gone");
    assert_eq!(rows_of(&fake, 2), 3, "wanda's is untouched");
}

/// A site whose Worker predates the two-step tables: nobody has it, nothing to delete.
#[test]
fn a_site_without_the_two_step_tables_has_nothing_to_clear() {
    let (fake, dir) = set_up();
    let from = fake.requests().len();
    fake.exec(
        DB,
        "DROP TABLE two_step_challenges; DROP TABLE two_step_recovery; DROP TABLE two_step;",
    );
    let r = off(&fake, &dir, "wanda", true);
    ok(&r);
    assert!(r.out.contains("Nothing needed clearing"), "{}", r.out);
    assert!(batches(&fake, from).is_empty());

    let r = reset(&fake, &dir, &yes());
    ok(&r);
    assert!(!r.out.contains("Two-step"), "{}", r.out);
    let sent = batches(&fake, from);
    assert!(
        sent[0].iter().all(|(s, _)| !s.contains("two_step")),
        "{sent:?}"
    );
}
