//! `blog admin two-step-off`: an owner who lost their phone and their recovery codes turns a
//! user's two-step sign-in off with only the Cloudflare token, the trust root of `blog admin
//! reset`. Same checks as the reset (folder lock, marker and site id); the one write is a
//! single D1 request ([`off_statements`]). `blog admin reset` sends the same deletes
//! ([`DELETES`]) for the owner it resets.

use crate::admin::{LOG_SQL, check_ours};
use crate::cloudflare::Client;
use crate::d1::Database;
use crate::deploy::{self, Lock, request_id};
use crate::setup::{Context, Failure, Run, printable};
use crate::text::Code;
use plumblog_i18n::{Key, key};
use plumblog_syslog::{Event, EventKind};
use serde_json::Value;
use std::io::Write;

/// Every two-step row of one user, as `(sql)` with the user id as the only parameter.
/// Challenges first (a sign-in waiting for its code ends), the secret last.
pub const DELETES: [&str; 3] = [
    "DELETE FROM two_step_challenges WHERE user_id = ?",
    "DELETE FROM two_step_recovery WHERE user_id = ?",
    "DELETE FROM two_step WHERE user_id = ?",
];

/// What the owner asked for.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The user whose two-step goes; any role, enabled or not.
    pub login: String,
    /// Without it: print the user's two-step state, change nothing.
    pub yes: bool,
}

/// A user's two-step, as read before anything changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// No secret: sign-in asks for no code.
    Off,
    /// Setup started, never confirmed with a code: sign-in does not ask yet.
    Pending,
    /// Sign-in with a password asks for a code.
    On,
}

impl State {
    fn line(self) -> Key {
        match self {
            Self::Off => key!("cli.admin.two_step_off"),
            Self::Pending => key!("cli.admin.two_step_pending"),
            Self::On => key!("cli.admin.two_step_on"),
        }
    }
}

/// Whether the database has the two-step tables: a site whose Worker predates migration
/// 0053 has none, so nobody on it can have two-step and there is nothing to delete.
pub(crate) fn has_tables(run: &Run, db: &Database) -> Result<bool, Failure> {
    let rows = db
        .rows(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'two_step'",
            &[],
        )
        .map_err(|e| run.api(&e))?;
    Ok(!rows.is_empty())
}

/// The user's two-step state, and whether any two-step row of theirs exists at all (a stray
/// recovery code or challenge counts, so `--yes` clears it too).
pub(crate) fn state(run: &Run, db: &Database, user: &str) -> Result<(State, bool), Failure> {
    let rows = db
        .rows(
            "SELECT (SELECT count(*) FROM two_step WHERE user_id = ?1) AS secret, \
             (SELECT count(*) FROM two_step WHERE user_id = ?1 AND enabled_at IS NOT NULL) AS on_, \
             (SELECT count(*) FROM two_step_recovery WHERE user_id = ?1) + \
             (SELECT count(*) FROM two_step_challenges WHERE user_id = ?1) AS rest",
            &[user],
        )
        .map_err(|e| run.api(&e))?;
    let n = |k: &str| {
        rows.first()
            .and_then(|r| r.get(k))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let state = match (n("secret"), n("on_")) {
        (0, _) => State::Off,
        (_, 0) => State::Pending,
        _ => State::On,
    };
    Ok((state, n("secret") + n("rest") > 0))
}

/// One line saying the user's two-step state.
pub(crate) fn state_line(run: &mut Run, login: &str, state: State) {
    run.line(state.line(), &[("login", login.to_string())]);
}

/// The `auth.two_step_changed` row: `at_ms, request_id, kind, detail`, shaped like
/// [`crate::admin::reset_log`] (ids only, never a secret or code).
#[must_use]
pub fn off_log(user: &str, now_ms: i64) -> [String; 4] {
    let event = Event::new(
        EventKind::TwoStepChanged,
        request_id("admin-two-step-off", now_ms),
        u64::try_from(now_ms).unwrap_or(0),
    )
    .subject("two-step")
    .field("user", user)
    .field("action", "cleared")
    .field("via", "cli");
    [
        event.at_ms().to_string(),
        event.request_id().as_str().to_string(),
        event.kind().as_str().to_string(),
        event.detail(),
    ]
}

/// The one D1 request of `two-step-off`, in order, as `(sql, params)`: the three deletes,
/// then the log row. Any prefix leaves the user with less two-step, which is the point.
#[must_use]
pub fn off_statements(user: &str, log: &[String; 4]) -> Vec<(&'static str, Vec<String>)> {
    let mut stmts: Vec<(&'static str, Vec<String>)> = DELETES
        .iter()
        .map(|sql| (*sql, vec![user.to_string()]))
        .collect();
    stmts.push((LOG_SQL, log.to_vec()));
    stmts
}

fn fail(run: &Run, code: Code, k: Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, run.cx.text, k, args)
}

/// The user `--login` names, any role, enabled or disabled: `(id, login)`.
fn user(run: &Run, db: &Database, login: &str) -> Result<(i64, String), Failure> {
    // `users.login` is COLLATE NOCASE, so this matches as sign-in does.
    let rows = db
        .rows("SELECT id, login FROM users WHERE login = ?", &[login])
        .map_err(|e| run.api(&e))?;
    rows.first()
        .and_then(|r| {
            Some((
                r.get("id")?.as_i64()?,
                r.get("login")?.as_str()?.to_string(),
            ))
        })
        .ok_or_else(|| {
            fail(
                run,
                Code::AdminTwoStepOffNoUser,
                key!("cli.error.admin_two_step_off_no_user"),
                &[("login", printable(login))],
            )
        })
}

/// `blog admin two-step-off`.
///
/// # Errors
/// [`Failure`] with a stable code; `admin.two_step_off_unconfirmed` (no `--yes`) after the
/// state line.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &Options,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let _lock = Lock::take(cx)?;
    let (st, site) = deploy::open(client, account_id, cx, out)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    let db = Database::new(client, site.db_id.clone());

    // Read only: is this our site, which user, and what they have.
    check_ours(&run, &site.worker, &db)?;
    let (id, login) = user(&run, &db, &opts.login)?;
    let id = id.to_string();
    let login = printable(&login);
    let (state, any) = if has_tables(&run, &db)? {
        state(&run, &db, &id)?
    } else {
        (State::Off, false)
    };
    state_line(&mut run, &login, state);
    if !opts.yes {
        if any {
            run.line(
                key!("cli.admin.two_step_off_plan"),
                &[("login", login.clone())],
            );
        }
        return Err(fail(
            &run,
            Code::AdminTwoStepOffUnconfirmed,
            key!("cli.error.admin_two_step_off_unconfirmed"),
            &[],
        ));
    }
    if !any {
        run.line(key!("cli.admin.two_step_off_nothing"), &[("login", login)]);
        return Ok(());
    }

    // The one write.
    let log = off_log(&id, cx.now_ms);
    let stmts = off_statements(&id, &log);
    let stmts: Vec<(&str, Vec<&str>)> = stmts
        .iter()
        .map(|(sql, v)| (*sql, v.iter().map(String::as_str).collect()))
        .collect();
    let stmts: Vec<(&str, &[&str])> = stmts.iter().map(|(sql, v)| (*sql, &v[..])).collect();
    db.batch(&stmts).map_err(|e| run.api(&e))?;
    run.line(key!("cli.admin.two_step_off_done"), &[("login", login)]);
    Ok(())
}
