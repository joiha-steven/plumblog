//! `blog backup check [<run>]`: proves the newest weekly copy restores, with the owner's own
//! Cloudflare login. The run is read and checked exactly as `blog restore --from-site-backup`
//! does, loaded into a scratch D1 database made for this check, compared with the manifest's
//! row counts, and the scratch database is deleted again when the check ends, passed or
//! failed. A check cut short (Ctrl-C, a lost reply to the create) can leave one behind; the
//! next check lists `plumblog-check-*` databases first and deletes them. The live database
//! and the live site are never read or written; nothing is saved to disk.

use crate::cloudflare::{ApiError, Call, Client, Endpoint};
use crate::d1::Database;
use crate::deploy::{Clock, Lock, Site, start_bucket_only, utc};
use crate::dump::ident;
use crate::restore::{self, site_backup};
use crate::setup::{Context, Failure, Run, printable};
use crate::text::Code;
use plumblog_i18n::key;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::PathBuf;

/// Tables counted per query, as restore does.
const CHUNK: usize = 50;
/// Rows of a failed check named in the verdict.
const SHOWN: usize = 3;

/// Name of a scratch database is this and the UTC time, lower case.
const PREFIX: &str = "plumblog-check-";

#[derive(Deserialize)]
struct Created {
    uuid: String,
}

#[derive(Deserialize)]
struct Listed {
    uuid: String,
    name: String,
}

/// When a scratch database was made, in ms since 1970, from its name: the prefix and
/// `yyyymmddThhmmssz` in lower case, nothing else, so no database of the owner's own is ever
/// taken for one.
fn made_at(name: &str) -> Option<i64> {
    let rest = name.strip_prefix(PREFIX)?;
    let bytes = rest.as_bytes();
    let shaped = bytes.len() == 16
        && bytes.iter().enumerate().all(|(i, c)| match i {
            8 => *c == b't',
            15 => *c == b'z',
            _ => c.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let field = |at: std::ops::Range<usize>| rest[at].parse::<i64>().ok();
    let (year, month, day) = (field(0..4)?, field(4..6)?, field(6..8)?);
    let (hour, minute, second) = (field(9..11)?, field(11..13)?, field(13..15)?);
    // Howard Hinnant's days_from_civil.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000)
}

/// A scratch database that no running check can still be using: made longer ago than an
/// import may take (restore's 30 minutes) plus 10, so a check running in another folder or on
/// another machine is never pulled from under itself.
fn is_abandoned(name: &str, now_ms: i64) -> bool {
    const IDLE_MS: i64 = 40 * 60 * 1000;
    made_at(name).is_some_and(|at| now_ms - at > IDLE_MS)
}

/// What the scratch database holds that the manifest does not say.
#[derive(Debug, PartialEq)]
enum Diff {
    Missing(String),
    Uncounted(String),
    Rows { table: String, got: u64, want: u64 },
}

/// The differences between the manifest's counts and the scratch database's (`got` lacks a
/// table that is not there), and the tables allowed to be short (the plugin's cleanup removed
/// orphans, spec #658) with `table want -> got`.
fn compare(
    want: &BTreeMap<String, u64>,
    got: &BTreeMap<String, Option<u64>>,
    reconciled: &[String],
) -> (Vec<Diff>, Vec<String>) {
    let (mut diffs, mut short) = (Vec::new(), Vec::new());
    for (table, &want) in want {
        let Some(&got) = got.get(table) else {
            diffs.push(Diff::Missing(table.clone()));
            continue;
        };
        let Some(got) = got else {
            diffs.push(Diff::Uncounted(table.clone()));
            continue;
        };
        if got == want {
            continue;
        }
        if got < want && reconciled.contains(table) {
            short.push(format!("{table} {want} -> {got}"));
        } else {
            diffs.push(Diff::Rows {
                table: table.clone(),
                got,
                want,
            });
        }
    }
    (diffs, short)
}

/// `20261206T030000Z` as `2026-12-06`.
fn date(id: &str) -> String {
    format!("{}-{}-{}", &id[..4], &id[4..6], &id[6..8])
}

/// A pragma's rows; `None` when D1 refuses it (`SQLITE_AUTH`).
fn pragma(
    db: &Database,
    sql: &str,
) -> Result<Option<Vec<serde_json::Map<String, Value>>>, ApiError> {
    match db.rows(sql, &[]) {
        Ok(rows) => Ok(Some(rows)),
        Err(e) if format!("{e:?}").contains("SQLITE_AUTH") => Ok(None),
        Err(e) => Err(e),
    }
}

/// Row counts of the tables the manifest names that exist in the scratch database.
fn counted(
    db: &Database,
    names: impl Iterator<Item = String>,
) -> Result<BTreeMap<String, Option<u64>>, ApiError> {
    let present: BTreeSet<String> = db
        .rows("SELECT name FROM sqlite_master WHERE type = 'table'", &[])?
        .iter()
        .filter_map(|r| r.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let tables: Vec<String> = names.filter(|t| present.contains(t)).collect();
    let mut got = BTreeMap::new();
    for chunk in tables.chunks(CHUNK) {
        let cols: Vec<String> = chunk
            .iter()
            .enumerate()
            .map(|(i, t)| format!("(SELECT count(*) FROM {}) AS c{i}", ident(t)))
            .collect();
        let rows = db.rows(&format!("SELECT {}", cols.join(", ")), &[])?;
        let row = rows.first().cloned().unwrap_or_default();
        for (i, t) in chunk.iter().enumerate() {
            let n = row.get(&format!("c{i}")).and_then(Value::as_u64);
            got.insert(t.clone(), n);
        }
    }
    Ok(got)
}

/// SQLite's own checks on the scratch database: what they found, as sentences. A check D1
/// refuses is said so and skipped.
fn sqlite_problems(run: &mut Run, db: &Database) -> Result<Vec<String>, Failure> {
    let mut problems = Vec::new();
    match pragma(db, "PRAGMA foreign_key_check").map_err(|e| run.api(&e))? {
        None => run.line(key!("cli.backup_check.fk_skipped"), &[]),
        Some(rows) if rows.is_empty() => run.line(key!("cli.backup_check.fk_ok"), &[]),
        Some(rows) => {
            let at = |r: &serde_json::Map<String, Value>, k: &str| {
                r.get(k).and_then(Value::as_str).unwrap_or("?").to_string()
            };
            let first = format!("{} -> {}", at(&rows[0], "table"), at(&rows[0], "parent"));
            problems.push(run.t(
                key!("cli.backup_check.problem_fk"),
                &[("n", rows.len().to_string()), ("first", printable(&first))],
            ));
        }
    }
    match pragma(db, "PRAGMA integrity_check").map_err(|e| run.api(&e))? {
        None => run.line(key!("cli.backup_check.integrity_skipped"), &[]),
        Some(rows) => {
            let said: Vec<String> = rows
                .iter()
                .filter_map(|r| r.values().next().and_then(Value::as_str))
                .take(SHOWN)
                .map(str::to_owned)
                .collect();
            if said == ["ok"] {
                run.line(key!("cli.backup_check.integrity_ok"), &[]);
            } else {
                problems.push(run.t(
                    key!("cli.backup_check.problem_integrity"),
                    &[("detail", printable(&said.join(", ")))],
                ));
            }
        }
    }
    Ok(problems)
}

/// Loads the dump into the scratch database and compares; `Ok` means it restores cleanly.
fn verify(
    run: &mut Run,
    site: &Site,
    clock: &dyn Clock,
    scratch: (&str, &str),
    dump: (&str, &site_backup::Manifest, &[u8]),
) -> Result<(), Failure> {
    let (id, manifest, bytes) = dump;
    // The import code addresses a site's database: here the scratch one stands in for it.
    let target = Site {
        account: site.account.clone(),
        worker: site.worker.clone(),
        origin: site.origin.clone(),
        db_name: scratch.1.to_string(),
        db_id: scratch.0.to_string(),
        bucket: site.bucket.clone(),
        turnstile: site.turnstile,
        domain: site.domain.clone(),
    };
    // restore's own "undo" and "reset credentials" advice is about a live site: the failure
    // is told in this command's words from its `detail`, and the undo is never shown.
    restore::import(run, &target, clock, bytes, "").map_err(|s| {
        let uncertain = s.failure.code == Code::RestoreImportUncertain;
        let detail = s.detail.trim_end_matches('.').to_string();
        let k = if uncertain {
            key!("cli.error.backup_check_import_uncertain")
        } else {
            key!("cli.error.backup_check_import")
        };
        Failure::new(
            Code::BackupCheckImport,
            run.cx.text,
            k,
            &[("run", id.to_string()), ("detail", detail)],
        )
    })?;
    let db = Database::new(run.client, scratch.0);
    let text = String::from_utf8_lossy(bytes);
    let got = counted(&db, manifest.rows.keys().cloned()).map_err(|e| run.api(&e))?;
    let (diffs, short) = compare(&manifest.rows, &got, &site_backup::reconciled(&text));
    let mut problems: Vec<String> = diffs
        .iter()
        .map(|d| match d {
            Diff::Missing(t) => run.t(
                key!("cli.backup_check.problem_missing"),
                &[("table", t.clone())],
            ),
            Diff::Uncounted(t) => run.t(
                key!("cli.backup_check.problem_uncounted"),
                &[("table", t.clone())],
            ),
            Diff::Rows { table, got, want } => run.t(
                key!("cli.backup_check.problem_rows"),
                &[
                    ("table", table.clone()),
                    ("got", got.to_string()),
                    ("want", want.to_string()),
                ],
            ),
        })
        .collect();
    if !short.is_empty() {
        run.line(
            key!("cli.restore.counts_reconciled"),
            &[("tables", printable(&short.join(", ")))],
        );
    }
    problems.extend(sqlite_problems(run, &db)?);
    if !problems.is_empty() {
        return Err(Failure::new(
            Code::BackupCheckDiffers,
            run.cx.text,
            key!("cli.error.backup_check_differs"),
            &[
                ("date", date(id)),
                ("run", id.to_string()),
                ("problems", problems.join("; ")),
            ],
        ));
    }
    run.line(
        key!("cli.backup_check.verdict_ok"),
        &[
            ("date", date(id)),
            ("run", id.to_string()),
            ("tables", manifest.rows.len().to_string()),
            ("rows", manifest.rows.values().sum::<u64>().to_string()),
        ],
    );
    Ok(())
}

/// Deletes the scratch database; a failure names it and says how to remove it by hand.
fn delete(run: &mut Run, id: &str, name: &str) -> Result<(), Failure> {
    let call = Call::new(Endpoint::D1Delete).param("database_id", id);
    match run.client.call(&call) {
        Ok(_) => {
            run.line(
                key!("cli.backup_check.deleted"),
                &[("name", name.to_string())],
            );
            Ok(())
        }
        Err(e) => Err(Failure::new(
            Code::BackupCheckLeftover,
            run.cx.text,
            key!("cli.error.backup_check_leftover"),
            &[
                ("name", name.to_string()),
                ("reason", printable(&e.message(run.cx.text))),
            ],
        )),
    }
}

/// Deletes the scratch databases an earlier check left (cut short, or a lost create reply),
/// and says so. One that cannot be deleted is shown and does not stop this check.
fn clear_leftovers(run: &mut Run, site: &Site) -> Result<(), Failure> {
    let all: Vec<Listed> = run
        .client
        .call_all_as(&Call::new(Endpoint::D1List), 100, None)
        .map_err(|e| run.api(&e))?;
    let left: Vec<&Listed> = all
        .iter()
        .filter(|d| is_abandoned(&d.name, run.cx.now_ms) && d.name != site.db_name)
        .collect();
    if left.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = left.iter().map(|d| d.name.clone()).collect();
    run.line(
        key!("cli.backup_check.leftover_found"),
        &[
            ("n", left.len().to_string()),
            ("names", printable(&names.join(", "))),
        ],
    );
    for d in left {
        if let Err(f) = delete(run, &d.uuid, &d.name) {
            run.raw(&f.message);
        }
    }
    Ok(())
}

/// The owner's private key for an encrypted copy, as `blog restore` takes it: the file given
/// (`--key-file`), else the key itself from the environment. Held in memory, never saved.
#[derive(Default)]
pub struct Key {
    pub file: Option<PathBuf>,
    pub text: Option<String>,
}

/// `blog backup check`. `wanted`: a run id, or `""` for the newest finished one. An encrypted
/// copy is opened with `key` (`restore.key_needed` / `restore.wrong_key` before any database is
/// made).
///
/// # Errors
/// [`Failure`] with a stable code; `restore.site_backup_missing` / `..._corrupt` before any
/// database is made; `backup.check_import_failed` and `backup.check_differs` after the scratch
/// database is deleted; `backup.check_leftover` when that deletion failed (its message names
/// the database). The live site is never changed.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    wanted: &str,
    key: Key,
    cx: &Context,
    clock: &dyn Clock,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let _lock = Lock::take(cx)?;
    let (st, site) = start_bucket_only(client, account_id, cx)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    clear_leftovers(&mut run, &site)?;
    let (id, manifest, bytes) = site_backup::download(
        &mut run,
        &site,
        wanted,
        &restore::Options {
            key_file: key.file,
            key_text: key.text,
            ..restore::Options::default()
        },
    )?;
    // D1 names are lower case.
    let name = format!("{PREFIX}{}", utc(cx.now_ms).1.to_ascii_lowercase());
    let made: Created = client
        .call_as(&Call::new(Endpoint::D1Create).json(json!({ "name": name })))
        .map_err(|e| {
            if e.code() == Code::NetworkWriteUncertain {
                // The reply was lost: it may exist, and its id is unknown. The next run lists and deletes it.
                return Failure::new(
                    Code::BackupCheckCreateUncertain,
                    cx.text,
                    key!("cli.error.backup_check_create_uncertain"),
                    &[
                        ("name", name.clone()),
                        ("detail", printable(&e.message(cx.text))),
                    ],
                );
            }
            run.api(&e)
        })?;
    run.line(key!("cli.backup_check.scratch"), &[("name", name.clone())]);
    let verdict = verify(
        &mut run,
        &site,
        clock,
        (&made.uuid, &name),
        (&id, &manifest, &bytes),
    );
    match (verdict, delete(&mut run, &made.uuid, &name)) {
        (Ok(()), Ok(())) => Ok(()),
        (Ok(()), Err(left)) => Err(left),
        (Err(e), Ok(())) => Err(e),
        // Both failed: the verdict is the answer, the leftover must still be seen.
        (Err(e), Err(left)) => {
            run.raw(&left.message);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(rows: &[(&str, u64)]) -> BTreeMap<String, u64> {
        rows.iter().map(|(t, n)| (t.to_string(), *n)).collect()
    }

    #[test]
    fn shortfall_counts_only_where_the_cleanup_may_remove_rows() {
        let want = m(&[("a", 3), ("b", 2), ("c", 1), ("d", 4)]);
        let got = m(&[("a", 3), ("b", 1), ("c", 2)])
            .into_iter()
            .map(|(t, n)| (t, Some(n)))
            .collect();
        let (diffs, short) = compare(&want, &got, &["b".to_string(), "c".to_string()]);
        assert_eq!(short, ["b 2 -> 1"]);
        assert_eq!(
            diffs,
            [
                Diff::Rows {
                    table: "c".into(),
                    got: 2,
                    want: 1
                },
                Diff::Missing("d".into())
            ]
        );
    }

    #[test]
    fn a_count_that_could_not_be_read_is_not_a_number() {
        let want = m(&[("a", 3)]);
        let got = BTreeMap::from([("a".to_string(), None)]);
        assert_eq!(compare(&want, &got, &[]).0, [Diff::Uncounted("a".into())]);
    }

    #[test]
    fn only_names_this_command_makes_are_scratch_databases() {
        assert!(made_at("plumblog-check-20261206t030000z").is_some());
        // 2026-09-21T14:13:20Z, as `deploy::utc(1_790_000_000_000)`.
        assert_eq!(
            made_at("plumblog-check-20260921t141320z"),
            Some(1_790_000_000_000)
        );
        let at = 1_790_000_000_000;
        assert!(!is_abandoned(
            "plumblog-check-20260921t141320z",
            at + 39 * 60_000
        ));
        assert!(is_abandoned(
            "plumblog-check-20260921t141320z",
            at + 41 * 60_000
        ));
        for no in [
            "plumblog-check-",
            "plumblog-check-Notes",
            "plumblog-check-a-b",
            "x-plumblog-check-1",
            "plumblog",
        ] {
            assert!(made_at(no).is_none(), "{no}");
        }
    }

    #[test]
    fn a_run_id_reads_as_a_date() {
        assert_eq!(date("20261206T030000Z"), "2026-12-06");
    }
}
