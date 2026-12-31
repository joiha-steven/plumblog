//! Keys a site made for itself while it had no `WEBHOOK_KEY` or `LIMIT_KEY` Worker secret
//! (a Deploy to Cloudflare install; `generated_keys`, migration 0035, docs/ARCHITECTURE.md
//! Users and auth). `blog deploy` and `blog setup` put each as the real Worker secret, with the
//! same value so sealed webhook secrets and live limiter counts stay valid; a later run deletes
//! the row. `blog restore` carries the rows across the import. The values only travel from D1
//! to the secrets API or to D1's own import: never printed, logged or kept in state (which
//! holds a hash of a moved one).

use std::fmt::Write as _;

use plumblog_i18n::key;
use plumblog_store::GENERATED_KEY_NAMES;
use serde_json::Value;

use crate::cloudflare::ApiError;
use crate::d1::Database;
use crate::setup::{self, Failure, LIMIT_KEY, Run, WEBHOOK_KEY, new_limit_key, new_webhook_key};
use crate::state::MovedKey;
use crate::text::Code;

/// How long a moved key's row stays. For a while after the secret is set, the version from
/// before it still answers in places, sees neither the secret nor (once deleted) the row, and
/// would make another key: a webhook sealed with that one could never be opened again.
const ROW_STAYS_MS: i64 = 10 * 60 * 1000;

/// The clock now, not `Context::now_ms`: that one is read before a prompt a person may leave
/// open and before a long export, so it could be older than the secret by more than
/// [`ROW_STAYS_MS`].
fn clock_ms() -> i64 {
    crate::media_clean::now_ms()
}

const TABLE_SQL: &str =
    "SELECT 1 AS x FROM sqlite_master WHERE type = 'table' AND name = 'generated_keys'";

/// The rows as `(name, value, created_at)`, names outside the table's CHECK skipped (not
/// ours to put); none when the table does not exist yet (a site before migration 0035).
fn read(db: &Database) -> Result<Vec<(String, String, i64)>, ApiError> {
    if db.rows(TABLE_SQL, &[])?.is_empty() {
        return Ok(Vec::new());
    }
    let rows = db.rows("SELECT * FROM generated_keys ORDER BY name", &[])?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let name = r.get("name").and_then(Value::as_str)?;
            let value = r.get("value").and_then(Value::as_str)?;
            let at = r.get("created_at").and_then(Value::as_i64).unwrap_or(0);
            GENERATED_KEY_NAMES
                .contains(&name)
                .then(|| (name.to_owned(), value.to_owned(), at))
        })
        .collect())
}

/// Moves every row whose secret is missing into that secret on `worker`; `fresh` are the
/// `(name, value)` rows this run made itself (said as a new secret, not a move). The row goes
/// in a later run, [`ROW_STAYS_MS`] on. A row whose secret was set some other way stays: the
/// Worker reads the secret first, and the CLI cannot read a secret to compare, so the row may
/// be the only copy of the key that older webhook secrets were sealed with. Any failure stops
/// the command with the row in place, so the next run tries again and nothing is lost.
fn move_rows(
    run: &mut Run,
    worker: &str,
    db: &Database,
    secrets: &[String],
    fresh: &[(&str, String)],
) -> Result<(), Failure> {
    for (name, value, _) in read(db).map_err(|e| run.api(&e))? {
        if secrets.contains(&name) {
            let hash = setup::code_hash(&value);
            let ours = |m: &MovedKey| m.name == name && m.sha256 == hash;
            match run.state.moved_keys.iter().find(|m| ours(m)) {
                None => run.line(key!("cli.deploy.key_row_kept"), &[("name", name)]),
                Some(m) if clock_ms() - m.at < ROW_STAYS_MS => row_later(run, &name),
                Some(_) => {
                    // Only the row that was read: a value changed since stays.
                    db.query(
                        "DELETE FROM generated_keys WHERE name = ? AND value = ?",
                        &[&name, &value],
                    )
                    .map_err(|e| run.api(&e))?;
                    run.update(|s| s.moved_keys.retain(|m| m.name != name))?;
                }
            }
            continue;
        }
        put_again(run, worker, &name, &value)?;
        // After the secret, never before: a hash saved for a secret that did not arrive could
        // later delete the row of a key the owner then set by hand.
        let moved = MovedKey {
            name: name.clone(),
            sha256: setup::code_hash(&value),
            at: clock_ms(),
        };
        run.update(|s| {
            s.moved_keys.retain(|m| m.name != moved.name);
            s.moved_keys.push(moved);
        })?;
        if fresh.iter().any(|(n, v)| *n == name && *v == value) {
            setup::secret_line(run, &name, true);
        } else {
            run.line(key!("cli.deploy.key_moved"), &[("name", name.clone())]);
        }
        row_later(run, &name);
    }
    Ok(())
}

/// The row is still readable in D1; says when it goes.
fn row_later(run: &mut Run, name: &str) {
    let minutes = (ROW_STAYS_MS / 60_000).to_string();
    run.line(
        key!("cli.deploy.key_row_later"),
        &[("name", name.to_string()), ("minutes", minutes)],
    );
}

/// Puts the secret, once more when the reply was lost: it may be set, and without a reply the
/// row could never be proven equal to it. This run saw no such secret, so the second put
/// replaces nothing but the first.
fn put_again(run: &mut Run, worker: &str, name: &str, value: &str) -> Result<(), Failure> {
    match setup::put_secret(run, worker, name, value) {
        Err(e) if e.code == Code::NetworkWriteUncertain => {
            setup::put_secret(run, worker, name, value)
        }
        done => done,
    }
}

/// `blog setup` steps 5b, 6 and 6b, and `blog deploy` before its upload (which inherits
/// `WEBHOOK_KEY`), on `worker`, whose secret names are `secrets`. Every key the Worker needs
/// ends as a secret, and a key the site already uses is never replaced (a new `WEBHOOK_KEY`
/// would lose every sealed webhook secret):
/// - with `live` (a plumblog Worker may be serving), a missing key is first made in D1 with the
///   Worker's own insert-if-absent, so a key the Worker makes at the same moment (a webhook
///   created meanwhile) and ours end as one row; without it (a new placeholder script, no
///   Worker code runs) it goes straight to the secret and never touches D1;
/// - then every row whose secret is missing becomes that secret ([`move_rows`]).
///
/// `say_set`: print a line for each secret already set (`blog setup` lists them all).
pub(crate) fn put_keys(
    run: &mut Run,
    worker: &str,
    db: &Database,
    secrets: &[String],
    (live, say_set): (bool, bool),
) -> Result<(), Failure> {
    let mut fresh = Vec::new();
    for name in [WEBHOOK_KEY, LIMIT_KEY] {
        if secrets.iter().any(|s| s == name) {
            if say_set {
                setup::secret_line(run, name, false);
            }
            continue;
        }
        let value = if name == WEBHOOK_KEY {
            run.random(new_webhook_key())?
        } else {
            run.random(new_limit_key())?
        };
        if !live {
            setup::put_secret(run, worker, name, &value)?;
            setup::secret_line(run, name, true);
            continue;
        }
        db.query(
            "INSERT INTO generated_keys (name, value, created_at) VALUES (?, ?, ?) \
             ON CONFLICT (name) DO NOTHING",
            &[name, &value, &run.cx.now_ms.to_string()],
        )
        .map_err(|e| run.api(&e))?;
        fresh.push((name, value));
    }
    move_rows(run, worker, db, secrets, &fresh)
}

/// `blog deploy`, after its migrations and before the upload that inherits `WEBHOOK_KEY`:
/// [`put_keys`] on the live Worker, quiet about secrets already set.
pub(crate) fn for_deploy(run: &mut Run, worker: &str, db: &Database) -> Result<(), Failure> {
    let secrets = setup::script_secrets(run.client, worker)
        .map_err(|e| run.api(&e))?
        .unwrap_or_default();
    put_keys(run, worker, db, &secrets, (true, false))
}

/// A restore's import: `drops`, the `dump`, then the rows. A dump never holds them
/// (`dump::rows::NO_ROWS`) and the import drops every table first, so without them a restore would
/// lose the keys the sealed webhook secrets and limiter counts depend on. One import: the rows
/// are back exactly when the dump is. A backup older than migration 0035 has no such table, so
/// the migration's own `CREATE TABLE IF NOT EXISTS` comes first (applying it after the import
/// is then a no-op). The rows are read just before the import; one the Worker makes in between
/// is lost, and it makes another.
pub(crate) fn restore_sql(db: &Database, drops: String, dump: &[u8]) -> Result<Vec<u8>, ApiError> {
    let rows = read(db)?;
    let mut sql = drops.into_bytes();
    sql.extend_from_slice(dump);
    if rows.is_empty() {
        return Ok(sql);
    }
    let create = crate::migrations::bundled()
        .into_iter()
        .find(|m| m.name == "0035_generated_keys.sql")
        .map(|m| m.sql)
        .unwrap_or_default();
    let mut out = format!("\n-- plumblog restore: the site's own keys\n{create}\n");
    let quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
    for (name, value, at) in rows {
        let _ = writeln!(
            out,
            "INSERT OR REPLACE INTO generated_keys (name, value, created_at) VALUES ({}, {}, {at});",
            quote(&name),
            quote(&value)
        );
    }
    sql.extend_from_slice(out.as_bytes());
    Ok(sql)
}
