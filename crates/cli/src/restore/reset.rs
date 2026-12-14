//! The credential reset a restore applies: the table of what it makes unusable, the SQL that
//! runs inside the import, and the same reset run afterwards (`--reset-credentials`).

use super::recipient;
use crate::cloudflare::ApiError;
use crate::d1::Database;
use crate::deploy::request_id;
use plumblog_model::api::ICON_PNG_SETTINGS;
use plumblog_store::{
    DEVICE_KEY_KEY, OWNER_RESET_KEYS, SETUP_CODE_EXPIRES_KEY, SETUP_CODE_HASH_KEY,
    WEEKLY_BACKUP_KEY,
};
use plumblog_syslog::EventKind;
use serde_json::Value;
use std::fmt::Write as _;

/// What a restore makes unusable, per table: the backup holds every credential as it was
/// then, so one revoked or ended since (a token, a session, an invite, a code) would work
/// again. Tokens are revoked, not deleted, so the owner still sees them. Two-step recovery
/// codes are deleted: the backup's may be used or replaced since (a leaked sheet would work
/// again); the account page then shows none left and the user makes new ones. Passwords,
/// passkeys, two-step secrets and users stay: changing them would lock the owner out (or turn
/// two-step off silently). A backup holds no `login_failures` or two-step sign-in challenges
/// (the dump leaves them out), so a restore starts them empty; what an old backup holds stays.
pub(super) const CREDENTIAL_RESET: &[(&str, &str)] = &[
    ("sessions", "DELETE FROM sessions"),
    (
        "api_tokens",
        "UPDATE api_tokens SET revoked_at = ? WHERE revoked_at IS NULL",
    ),
    ("invites", "DELETE FROM invites WHERE used_at IS NULL"),
    // WebAuthn challenges: short-lived, but one taken since the backup would be usable again.
    ("auth_challenges", "DELETE FROM auth_challenges"),
    ("two_step_recovery", "DELETE FROM two_step_recovery"),
    // The owner reset and setup codes, and the PNG icon hashes ([`reset_settings`]).
    ("settings", ""),
];

/// Added to [`CREDENTIAL_RESET`] for an allowed restore of another site's backup. A two-step
/// secret is sealed under a key derived from that site's `WEBHOOK_KEY`, which no backup holds
/// (a Worker secret, or a `generated_keys` row the dump leaves out) and which this CLI cannot
/// read: here it never opens, and with the recovery codes gone its user could not sign in with
/// a password. So two-step goes off for everyone in the import itself, and the run says so
/// (docs/decisions/2026-12-14-two-step-sign-in.md). This site's own backup keeps it: its key
/// never changes once made.
pub(super) const OTHER_SITE_RESET: &[(&str, &str)] = &[("two_step", "DELETE FROM two_step")];

/// Subject of the log row naming, one per line after it, the users whose two-step the import
/// turned off ([`two_step_off_logins`]).
const TWO_STEP_OFF_SUBJECT: &str = "restore: two-step turned off (another site's backup)";

fn two_step_off_id(now_ms: i64) -> String {
    request_id("restore-two-step", now_ms).as_str().to_string()
}

/// Settings rows a restore removes: the one-time codes (every owner reset key and the setup
/// code, which only works while no user exists; `blog setup` makes a new one), the device key
/// (a known-device cookie an attacker holds would stay valid; the next sign-in makes a new key,
/// as `blog admin reset` does), and the hashes
/// of the admin-drawn PNG icons. A backup holds those rows but not the PNG objects (it copies
/// what the `media` table lists), so a restored hash would link every page to icons that
/// answer 404; without it the site serves its SVG icons until Settings draws the PNGs again.
/// Also the weekly backup job's state, which a dump made before 0.1.3 can hold mid-run: restored,
/// the job would resume that old run, write over its finished parts and, on a failed check,
/// delete it (docs/decisions/2026-12-10-weekly-backup.md).
pub(super) fn reset_settings() -> Vec<&'static str> {
    OWNER_RESET_KEYS
        .iter()
        .copied()
        .chain([
            SETUP_CODE_HASH_KEY,
            SETUP_CODE_EXPIRES_KEY,
            DEVICE_KEY_KEY,
            WEEKLY_BACKUP_KEY,
        ])
        .chain(ICON_PNG_SETTINGS)
        .collect()
}

/// The statements of the credential reset for the tables in `present`, in order, as
/// `(sql, params)`; `now` is the revocation time (ms). Public so tools/worker-test replays
/// this exact SQL (crates/cli/tests/restore writes it to a fixture).
#[must_use]
pub fn credential_reset_statements(present: &[&str], now: &str) -> Vec<(String, Vec<String>)> {
    reset_statements(present, now, &reset_settings(), &[])
}

pub(super) fn reset_statements(
    present: &[&str],
    now: &str,
    keys: &[&str],
    extra: &[(&'static str, &'static str)],
) -> Vec<(String, Vec<String>)> {
    CREDENTIAL_RESET
        .iter()
        .chain(extra)
        .filter(|(t, _)| present.contains(t))
        .map(|(table, sql)| match *table {
            "api_tokens" => ((*sql).to_string(), vec![now.to_string()]),
            "settings" => (
                format!(
                    "DELETE FROM settings WHERE key IN ({})",
                    vec!["?"; keys.len()].join(", ")
                ),
                keys.iter().map(|k| (*k).to_string()).collect(),
            ),
            _ => ((*sql).to_string(), Vec::new()),
        })
        .collect()
}

/// Subject of the log row the import's own reset writes; its fields are the rows each delete
/// removed, which [`check_counts`] subtracts from the dump's counts.
pub(super) const IMPORT_RESET_SUBJECT: &str = "restore: credentials reset in the import";

/// The reset log row's request id for a run started at `now_ms`.
pub(super) fn import_reset_id(now_ms: i64) -> String {
    request_id("restore-reset", now_ms).as_str().to_string()
}

/// A reset parameter as an SQL literal: the time as a number, a settings key quoted.
pub(super) fn literal(v: &str) -> String {
    if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
        v.to_string()
    } else {
        format!("'{}'", v.replace('\'', "''"))
    }
}

/// The credential reset as SQL text, appended to the import file after the whole dump (every
/// row, long rows' appended pieces included), so it commits with the import or not at all: no
/// moment exists when the backup's sessions and tokens work. Only the tables the dump creates
/// (`present`); step 8 repeats it for tables later migrations add. First a `system_log` row
/// counting what each delete removes, then the statements of
/// [`credential_reset_statements`] with their parameters inlined; for `other_site`, also
/// [`OTHER_SITE_RESET`], after a log row naming whom it turns two-step off for.
#[must_use]
pub fn import_reset_sql(present: &[&str], now_ms: i64, other_site: bool) -> String {
    let keys = recipient::import_reset(reset_settings());
    let extra = if other_site { OTHER_SITE_RESET } else { &[] };
    let stmts: Vec<String> = reset_statements(present, &now_ms.to_string(), &keys, extra)
        .into_iter()
        .map(|(sql, params)| {
            let mut params = params.iter();
            sql.split('?')
                .enumerate()
                .map(|(i, part)| {
                    let p = if i == 0 {
                        String::new()
                    } else {
                        params.next().map(|v| literal(v)).unwrap_or_default()
                    };
                    p + part
                })
                .collect()
        })
        .collect();
    let mut out = String::from("\n-- plumblog restore: credential reset\n");
    let logged = present.contains(&"system_log");
    if other_site && logged && ["two_step", "users"].iter().all(|t| present.contains(t)) {
        let _ = writeln!(
            out,
            "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) \
             VALUES ({now_ms}, {}, {}, NULL, NULL, {} || coalesce((SELECT group_concat(l, '') \
             FROM (SELECT char(10) || u.login AS l FROM two_step t JOIN users u ON u.id = \
             t.user_id WHERE t.enabled_at IS NOT NULL ORDER BY u.login)), ''));",
            literal(&two_step_off_id(now_ms)),
            literal(EventKind::Migration.as_str()),
            literal(TWO_STEP_OFF_SUBJECT),
        );
    }
    if logged {
        let mut detail = literal(IMPORT_RESET_SUBJECT);
        for sql in &stmts {
            let Some(rest) = sql.strip_prefix("DELETE FROM ") else {
                continue;
            };
            let table = rest.split(' ').next().unwrap_or_default();
            let _ = write!(
                detail,
                " || char(10) || {} || char(9) || (SELECT count(*) FROM {rest})",
                literal(table)
            );
        }
        let _ = writeln!(
            out,
            "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) \
             VALUES ({now_ms}, {}, {}, NULL, NULL, {detail});",
            literal(&import_reset_id(now_ms)),
            literal(EventKind::Migration.as_str()),
        );
    }
    for sql in stmts {
        let _ = writeln!(out, "{sql};");
    }
    out
}

/// Rows the import's own reset removed per table, from its log row; `None` when it cannot be
/// read (no `system_log` in the dump, or the read failed).
pub(super) fn import_reset_counts(db: &Database, now_ms: i64) -> Option<Vec<(String, u64)>> {
    let rows = db
        .rows(
            // The newest: a backup taken after an earlier restore holds that one's row.
            "SELECT detail FROM system_log WHERE request_id = ? ORDER BY id DESC LIMIT 1",
            &[&import_reset_id(now_ms)],
        )
        .ok()?;
    let detail = rows.first()?.get("detail")?.as_str()?.to_string();
    let mut lines = detail.split('\n');
    (lines.next()? == IMPORT_RESET_SUBJECT).then_some(())?;
    lines
        .map(|l| {
            let (t, n) = l.split_once('\t')?;
            Some((t.to_string(), n.parse().ok()?))
        })
        .collect()
}

/// The users whose two-step the import turned off, from its log row; `None` without that row
/// (the dump had no `two_step` table, so nobody had it on).
///
/// # Errors
/// The D1 read.
pub(super) fn two_step_off_logins(
    db: &Database,
    now_ms: i64,
) -> Result<Option<Vec<String>>, ApiError> {
    let rows = db.rows(
        "SELECT detail FROM system_log WHERE request_id = ? ORDER BY id DESC LIMIT 1",
        &[&two_step_off_id(now_ms)],
    )?;
    let detail = rows
        .first()
        .and_then(|r| r.get("detail"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut lines = detail.split('\n');
    if lines.next() != Some(TWO_STEP_OFF_SUBJECT) {
        return Ok(None);
    }
    Ok(Some(lines.map(str::to_string).collect()))
}

/// Makes every credential from the backup unusable, in one D1 request after reading which
/// tables exist (an old backup whose migrations failed may lack one). Every statement only
/// removes or revokes, so running it twice changes nothing more.
pub(super) fn reset_credentials_in(db: &Database, now_ms: i64) -> Result<(), ApiError> {
    // Constant table names, so quoting them as string literals is safe.
    let names: Vec<String> = CREDENTIAL_RESET
        .iter()
        .map(|(t, _)| format!("'{t}'"))
        .collect();
    let present: Vec<String> = db
        .rows(
            &format!(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ({})",
                names.join(", ")
            ),
            &[],
        )?
        .iter()
        .filter_map(|r| r.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let present: Vec<&str> = present.iter().map(String::as_str).collect();
    let stmts = credential_reset_statements(&present, &now_ms.to_string());
    if stmts.is_empty() {
        return Ok(());
    }
    let params: Vec<Vec<&str>> = stmts
        .iter()
        .map(|(_, v)| v.iter().map(String::as_str).collect())
        .collect();
    let batch: Vec<(&str, &[&str])> = stmts
        .iter()
        .zip(&params)
        .map(|((sql, _), v)| (sql.as_str(), v.as_slice()))
        .collect();
    db.batch(&batch).map(drop)
}
