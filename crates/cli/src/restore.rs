//! `blog restore <file.sql>`: the database replaced by a dump (`blog backup`,
//! `blog deploy --export`, crates/cli/src/dump.rs), also one older than Time Travel's 7 days. The order and the
//! guards are in docs/ARCHITECTURE.md (Site-specific state); nothing changes before the
//! Time Travel bookmark is saved in `site.local.toml`.
//!
//! The import is D1's own, with the calls wrangler 4.160.0 makes for
//! `d1 execute --file --remote` (wrangler-dist/cli.js `executeRemotely`,
//! `uploadAndBeginIngestion`, `pollUntilComplete`, near line 240040): `init` with the file's
//! MD5, a `PUT` of the bytes to the presigned `upload_url` (no token), `ingest`, then `poll`
//! until `complete` or `error`.

mod import;
pub mod media;
mod notes;
mod parse;
mod recipient;
mod redirects;
mod reset;
mod sealed;
pub(crate) use import::import;
use import::{after_import, check_counts, check_live};
pub use parse::{Dump, date_from_name, parse};
use parse::{Tok, columns, group, is_word, name_of, statements, string_value, table_at};
use reset::{CREDENTIAL_RESET, import_reset_counts, reset_credentials_in};
pub use reset::{credential_reset_statements, import_reset_sql};
pub use sealed::KEY_ENV;
pub mod site_backup;
mod stopped;

use crate::backup::md5_hex;
use crate::bundle::Bundle;
use crate::cloudflare::client::base_override_ok;
use crate::cloudflare::token::scrub;
use crate::cloudflare::{ApiToken, Call, Client, Endpoint};
use crate::d1::{self, Database};
use crate::deploy::{
    self, Clock, Lock, Site, at_ms, log_events, open, plain_agent, request_id, str_at, utc,
};
use crate::migrations;
use crate::setup::{self, Context, Failure, Run, printable};
use crate::state::{RollbackRecord, SiteState, push_capped};
use crate::text::Code;
use plumblog_i18n::{Key, key};
use plumblog_store::SITE_ID_KEY;
use plumblog_syslog::{Event, EventKind};
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;
use stopped::{Stopped, api, import_failed, stopped, uncertain, upload_failed, upload_mismatch};

/// How long the import may take before `blog` stops watching it (wrangler polls forever).
const IMPORT_BUDGET: Duration = Duration::from_mins(30);
const POLL_WAIT: Duration = Duration::from_secs(1);
const UPLOAD_TIMEOUT: Duration = Duration::from_mins(30);
/// The kind of the `rollbacks` record a restore writes.
const KIND: &str = "file";

/// What the owner asked for. `Debug` by hand (restore/sealed.rs): it never prints `key_text`.
#[derive(Clone, Default)]
pub struct Options {
    /// The `.sql` file, relative to the site folder or absolute.
    pub file: PathBuf,
    /// Without it: check, print the plan, change nothing.
    pub yes: bool,
    /// As `blog deploy`: the code whose migrations the restored database must match.
    pub bundle: Option<PathBuf>,
    pub build: bool,
    pub release: Option<crate::release::Release>,
    /// Restore a backup whose `site_id` is not this site's.
    pub allow_other_site: bool,
    /// `--from-site-backup`: the weekly backup plugin's run (`""`: the newest), downloaded first.
    pub from_site_backup: Option<String>,
    /// `--key-file`, else `key_text` (`PLUMBLOG_BACKUP_KEY`): opens an encrypted backup.
    pub key_file: Option<PathBuf>,
    pub key_text: Option<String>,
}

// --- Reading the dump ---

/// Why a file is not a backup; each has a locale key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    NotText,
    Unterminated,
    NoMigrationsTable,
    NoSettingsTable,
    RowBeforeTable,
    RowUnreadable,
    /// No row counts at the end: a cut file, or not a plumblog dump.
    NoRowCounts,
}

impl Reason {
    fn key(self) -> Key {
        match self {
            Self::NotText => key!("cli.restore.reason_not_text"),
            Self::Unterminated => key!("cli.restore.reason_unterminated"),
            Self::NoMigrationsTable => key!("cli.restore.reason_no_migrations"),
            Self::NoSettingsTable => key!("cli.restore.reason_no_settings"),
            Self::RowBeforeTable => key!("cli.restore.reason_row_before_table"),
            Self::RowUnreadable => key!("cli.restore.reason_row_unreadable"),
            Self::NoRowCounts => key!("cli.restore.reason_no_counts"),
        }
    }
}

/// A quoted SQL name.
/// Tables the Worker empties of expired or spent rows by itself, on its cron or on use
/// (`crates/worker/src/d1`: `auth.rs` sessions, `signin.rs` challenges and login failures,
/// `log.rs` retention and spent refusal-log claims, `webhooks.rs` delivered jobs, `jobs.rs` expired uploads in parts), plus
/// `rate_counts`, which is never pruned (one row per caller, reset in place, so its count only
/// grows with new callers) and is listed only because it is live counter state, like the log
/// claims, not content. Fewer rows in them after an import is
/// the site at work, not a lost row: it only warns. Every other table keeps the hard check.
pub const SELF_PRUNING: &[&str] = &[
    "sessions",
    "auth_challenges",
    "login_failures",
    "system_log",
    "webhook_deliveries",
    "log_claims",
    "rate_counts",
    // Uploads in progress: the dump carries no rows ([`crate::dump`]), and the Worker's cron
    // aborts and deletes expired ones, so a live count is never a lost row.
    "media_uploads",
    "media_upload_parts",
    // Taken (deleted) by every code attempt and expiring in minutes; the dump carries none.
    "two_step_challenges",
];

/// The command that finishes a restore whose credential reset failed (`blog restore
/// --reset-credentials --yes`, [`reset_credentials`]).
pub const RESET_COMMAND: &str = "blog restore --reset-credentials --yes";

/// What the owner must do after the reset; `date` is the backup's.
fn after_reset(run: &mut Run, db: &Database, date: &str) {
    run.line(key!("cli.restore.credentials_reset"), &[]);
    // An empty `users` table takes a setup code (setup's own rule, `create_first_owner`); users
    // without an active owner have no CLI way in. A failed read only loses these hints.
    let row = db
        .rows(
            "SELECT count(*) AS users, (SELECT count(*) FROM users WHERE role = 'owner' \
             AND disabled_at IS NULL) AS owners FROM users",
            &[],
        )
        .ok()
        .and_then(|r| r.into_iter().next());
    let n = |k: &str| row.as_ref().and_then(|r| r.get(k)).and_then(Value::as_u64);
    if n("users") == Some(0) {
        run.line(key!("cli.restore.credentials_next_no_owner"), &[]);
    } else {
        run.line(key!("cli.restore.credentials_next"), &[]);
        if n("owners") == Some(0) {
            run.line(key!("cli.restore.credentials_no_active_owner"), &[]);
        }
    }
    run.line(
        key!("cli.restore.credentials_redo"),
        &[("date", date.to_string())],
    );
}

/// Outcomes after which the backup's credentials may still work: killed or cut off after the
/// import began, or a failed reset.
const UNRESET: &[&str] = &["importing", "import_uncertain", "credentials_not_reset"];

/// The newest database change from this folder, if it is a file restore that may have left the
/// backup's credentials usable. A later restore or Time Travel rollback supersedes it.
fn unreset(st: &SiteState) -> Option<RollbackRecord> {
    st.rollbacks
        .iter()
        .rev()
        .find(|r| r.kind == KIND || r.kind == "database")
        .filter(|r| r.kind == KIND && r.outcome.as_deref().is_some_and(|o| UNRESET.contains(&o)))
        .cloned()
}

/// Printed by `blog restore`, `blog deploy` and `blog backup` while [`unreset`] finds one, so a
/// restore killed between the import and its credential reset is never forgotten.
pub(crate) fn remind_reset(run: &mut Run) {
    if let Some(r) = unreset(&run.state) {
        run.line(
            key!("cli.restore.reset_reminder"),
            &[
                ("file", printable(&r.to)),
                ("at", r.at),
                ("command", RESET_COMMAND.to_string()),
            ],
        );
    }
}

/// The backup's date, from its file name.
fn backup_date(run: &Run, file: &std::path::Path) -> String {
    date_from_name(
        &file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
    .unwrap_or_else(|| run.t(key!("cli.restore.date_unknown"), &[]))
}

/// How far the content version moves past the highest value read before the import: the
/// live site keeps bumping it during the upload and the import, and none of those values may
/// come back for pages cached under them.
const VERSION_MARGIN: i64 = 1000;

fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

// --- The run ---

fn fail(run: &Run, code: Code, k: Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, run.cx.text, k, args)
}

/// Replaces this run's record (found by time and kind) in the file as it is now.
fn put_record(run: &mut Run, rec: &RollbackRecord) -> Result<(), Failure> {
    run.update(|s| {
        match s
            .rollbacks
            .iter_mut()
            .rev()
            .find(|r| r.at == rec.at && r.kind == KIND)
        {
            Some(mine) => *mine = rec.clone(),
            None => push_capped(&mut s.rollbacks, rec.clone()),
        }
    })
}

/// Cloudflare's words from an import reply: `error`, `errors` and `messages`, shown safely.
fn reply_words(run: &Run, r: &Value, hide: &str) -> String {
    let mut words = Vec::new();
    if let Some(e) = str_at(r, "error") {
        words.push(e.to_string());
    }
    for k in ["errors", "messages"] {
        for v in r.get(k).and_then(Value::as_array).into_iter().flatten() {
            let s = v
                .as_str()
                .map(str::to_string)
                .or_else(|| str_at(v, "message").map(str::to_string));
            if let Some(s) = s.filter(|s| !words.contains(s)) {
                words.push(s);
            }
        }
    }
    let text = words.join("; ");
    // `hide` is the signed upload URL; one that cannot be scrubbed hides every word.
    let text = match ApiToken::new(hide) {
        Ok(hidden) => scrub(&text, &[&hidden]),
        Err(_) if hide.is_empty() => text,
        Err(_) => "[hidden]".into(),
    };
    printable(&run.client.scrub(&text, &[]))
}

/// Step 3: what the restore will do.
fn plan(
    run: &mut Run,
    opts: &Options,
    shown: &str,
    bytes: usize,
    db_name: &str,
    pending: &[String],
) {
    let date = backup_date(run, &opts.file);
    run.line(
        key!("cli.restore.plan_file"),
        &[
            ("file", shown.to_string()),
            ("bytes", bytes.to_string()),
            ("date", date),
        ],
    );
    run.line(
        key!("cli.restore.plan_replace"),
        &[("database", db_name.to_string())],
    );
    if pending.is_empty() {
        run.line(key!("cli.restore.plan_no_pending"), &[]);
    } else {
        run.line(
            key!("cli.restore.plan_pending"),
            &[("list", pending.join(", "))],
        );
    }
}

/// Step 1: the file, read and checked locally.
fn read_file(cx: &Context, opts: &Options, shown: &str) -> Result<(Vec<u8>, Dump), Failure> {
    checked(cx, shown, sealed::read(cx, opts, shown)?)
}

/// A dump's bytes, read or decrypted, checked as a backup.
fn checked(cx: &Context, shown: &str, bytes: Vec<u8>) -> Result<(Vec<u8>, Dump), Failure> {
    let not_backup = |r: Reason| {
        Failure::new(
            Code::RestoreNotABackup,
            cx.text,
            key!("cli.error.restore_not_a_backup"),
            &[
                ("path", shown.to_string()),
                ("reason", cx.text.t(r.key(), &[])),
            ],
        )
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| not_backup(Reason::NotText))?;
    let dump = parse(text).map_err(not_backup)?;
    redirects::check(cx.text, shown, text)?;
    Ok((bytes, dump))
}

/// Steps 5-8: the import, the row counts, migrations, the content version and the
/// credential reset.
fn replace(
    run: &mut Run,
    db: &Database,
    site: &Site,
    clock: &dyn Clock,
    (bytes, dump, other_site): (&[u8], &Dump, bool),
    version_before: Option<i64>,
    (mark, undo, date): (&str, &str, &str),
) -> Result<(), Stopped> {
    let (drops, sequences) =
        crate::restore_drop::drop_sql(db).map_err(|e| api("failed", run, &e))?;
    // Read again just before the import: the site kept running since step 2.
    let now = d1::content_version(db).map_err(|e| api("failed", run, &e))?;
    let floor = version_before
        .max(now)
        .unwrap_or(0)
        .saturating_add(VERSION_MARGIN);
    let present: Vec<&str> = dump.counts.iter().map(|(t, _)| t.as_str()).collect();
    let mut sql =
        crate::generated_keys::restore_sql(db, drops, bytes).map_err(|e| api("failed", run, &e))?;
    sql.extend_from_slice(import_reset_sql(&present, run.cx.now_ms, other_site).as_bytes());
    let keep = recipient::keep_sql(db).map_err(|e| api("failed", run, &e))?;
    sql.extend_from_slice(keep.as_bytes());
    let reply = match import(run, site, clock, &sql, undo) {
        Ok(r) => r,
        // The import may have run: reset anyway, which is safe if it did not (everyone
        // signs in again).
        Err(s) if s.outcome == "import_uncertain" => {
            if let Err(r) = final_reset(run, db, date, undo) {
                let f = &r.failure;
                let _ = writeln!(run.out, "{}", run.cx.text.error_line(f.code, &f.message));
            }
            return Err(s);
        }
        Err(s) => return Err(s),
    };
    // Migrations and the version run even when rows are missing, so the database matches
    // the code and no stale page is served until the owner undoes the restore.
    let deleted = import_reset_counts(db, run.cx.now_ms);
    let counted = check_counts(
        run,
        db,
        (&dump.counts, &dump.reconciled),
        (deleted.as_deref(), other_site),
        undo,
    );
    raise_sequences(run, db, &sequences, &dump.sequences);
    let after = after_import(run, db, &reply, floor, mark);
    // The import already reset the tables the dump has; again, last, for those the migrations
    // created and for anything signed in since.
    let reset = final_reset(run, db, date, undo);
    // The imported plugins table may differ from the markers the Worker reads.
    crate::markers::reconcile(run, site, db);
    // The first failure is the answer; the others are printed.
    let mut first = None;
    for r in [counted, after, reset] {
        let Err(s) = r else { continue };
        if first.is_none() {
            first = Some(s);
        } else {
            let f = &s.failure;
            let _ = writeln!(run.out, "{}", run.cx.text.error_line(f.code, &f.message));
        }
    }
    first.map_or(Ok(()), Err)
}

/// Step 8: the credential reset as its own request, then the advice.
fn final_reset(run: &mut Run, db: &Database, date: &str, undo: &str) -> Result<(), Stopped> {
    match reset_credentials_in(db, run.cx.now_ms) {
        Ok(()) => {
            after_reset(run, db, date);
            Ok(())
        }
        Err(e) => {
            let detail = printable(&e.message(run.cx.text));
            let failure = fail(
                run,
                Code::RestoreCredentialsNotReset,
                key!("cli.error.restore_credentials_not_reset"),
                &[
                    ("detail", detail.clone()),
                    ("command", RESET_COMMAND.to_string()),
                    ("undo", undo.to_string()),
                ],
            );
            Err(stopped("credentials_not_reset", failure, detail))
        }
    }
}

/// `blog restore --reset-credentials --yes`: only the last step of a restore, for one whose
/// reset failed (or whose import was uncertain but applied). Safe to repeat.
///
/// # Errors
/// [`Failure`] with a stable code; `restore.credentials_not_reset` when the write fails.
pub fn reset_credentials(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let _lock = Lock::take(cx)?;
    let (st, site) = open(client, account_id, cx, out)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    remind_reset(&mut run);
    let db = Database::new(client, site.db_id.clone());
    migrations::check_ours(&db).map_err(|e| setup::migration_error(&run, e))?;
    // Only a restore still waiting for its reset is cleared; a newer Time Travel rollback
    // supersedes it. The date shown is that restore's, else the newest restore's.
    let pending = unreset(&run.state);
    let shown = pending.clone().or_else(|| {
        run.state
            .rollbacks
            .iter()
            .rev()
            .find(|r| r.kind == KIND)
            .cloned()
    });
    let date = shown.as_ref().map_or_else(
        || run.t(key!("cli.restore.date_unknown"), &[]),
        |r| backup_date(&run, std::path::Path::new(&r.to)),
    );
    reset_credentials_in(&db, cx.now_ms).map_err(|e| {
        fail(
            &run,
            Code::RestoreCredentialsNotReset,
            key!("cli.error.restore_reset_failed"),
            &[
                ("detail", printable(&e.message(cx.text))),
                ("command", RESET_COMMAND.to_string()),
            ],
        )
    })?;
    after_reset(&mut run, &db, &date);
    if let Some(mut rec) = pending {
        rec.outcome = Some("restored".into());
        put_record(&mut run, &rec)?;
    }
    Ok(())
}

/// Raises every AUTOINCREMENT mark to the higher of its live value before the import and the
/// dump's, so ids handed out since the backup are never reused. Outside the import, because
/// D1 may refuse writes to `sqlite_sequence`: a refusal only warns (printed and logged), the
/// restored data stands.
fn raise_sequences(run: &mut Run, db: &Database, live: &[(String, i64)], dumped: &[(String, i64)]) {
    let mut marks: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
    for (t, seq) in live.iter().chain(dumped) {
        let m = marks.entry(t.as_str()).or_insert(*seq);
        *m = (*m).max(*seq);
    }
    if marks.is_empty() {
        return;
    }
    let sql: Vec<String> = marks
        .iter()
        .flat_map(|(t, seq)| crate::dump::raise_sequence(t, *seq))
        .collect();
    let stmts: Vec<(&str, &[&str])> = sql.iter().map(|s| (s.as_str(), &[][..])).collect();
    let Err(e) = db.batch(&stmts) else {
        return;
    };
    let detail = printable(&e.message(run.cx.text));
    let warning = run.t(
        key!("cli.restore.sequence_warning"),
        &[("detail", detail.clone())],
    );
    let _ = writeln!(run.out, "{warning}");
    let event = Event::new(
        EventKind::Migration,
        request_id("restore", run.cx.now_ms),
        at_ms(run.cx),
    )
    .subject(&format!(
        "restore: AUTOINCREMENT marks not raised, ids may be reused: {detail}"
    ));
    log_events(run, db, &[event]);
}

/// `blog restore`. Progress goes to `out` as each step finishes.
///
/// # Errors
/// [`Failure`] with a stable code; `restore.unconfirmed` (no `--yes`) after the plan.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &Options,
    cx: &Context,
    clock: &dyn Clock,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let deploy_opts = deploy::Options {
        bundle: opts.bundle.clone(),
        build: opts.build,
        release: opts.release.clone(),
        ..deploy::Options::default()
    };
    let _lock = Lock::take(cx)?;
    // 1. The file, locally; a site backup's once downloaded, after the token check.
    let local = site_backup::local(cx, opts)?;
    deploy::check_source(&deploy_opts, cx.text)?;

    // 2. The live site and the code, read only.
    let (st, site) = open(client, account_id, cx, out)?;
    let client: &Client = client;
    let mut first = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    remind_reset(&mut first);
    let (ref opts, shown, bytes, dump) = site_backup::file(&mut first, &site, opts, local)?;
    let (_, b) = deploy::bundle(&mut first, &deploy_opts)?;
    let bcx = Context {
        dir: cx.dir,
        migrations: &b.migrations,
        now_ms: cx.now_ms,
        text: cx.text,
    };
    let Run { out, state, .. } = first;
    let mut run = Run {
        client,
        cx: &bcx,
        out,
        state,
        secrets: Vec::new(),
    };
    let db = Database::new(client, site.db_id.clone());
    let (pending, version_before, other_site) = check_live(&mut run, &db, &dump, &b, opts, &shown)?;

    // 3. The plan.
    plan(&mut run, opts, &shown, bytes.len(), &site.db_name, &pending);
    if !opts.yes {
        return Err(fail(
            &run,
            Code::RestoreUnconfirmed,
            key!("cli.error.restore_unconfirmed"),
            &[("path", shown)],
        ));
    }

    // 4. The bookmark, saved before anything changes.
    let mark = migrations::bookmark(&db, client).map_err(|e| run.api(&e))?;
    let undo = setup::ROLLBACK_COMMAND.replace("{bookmark}", &mark);
    let (at, _) = utc(cx.now_ms);
    let mut rec = RollbackRecord {
        at,
        kind: KIND.into(),
        to: shown.clone(),
        previous: Some(mark.clone()),
        smoke: None,
        outcome: Some("started".into()),
    };
    run.update(|s| push_capped(&mut s.rollbacks, rec.clone()))?;
    run.line(key!("cli.restore.bookmark"), &[("bookmark", mark.clone())]);
    run.line(key!("cli.restore.undo"), &[("command", undo.clone())]);
    run.line(key!("cli.restore.cancels"), &[]);

    // From here the backup's credentials may be live until step 8: a run killed meanwhile
    // leaves this outcome, which later commands remind the owner of.
    rec.outcome = Some("importing".into());
    put_record(&mut run, &rec)?;

    // 5-8. Import, migrations, cache version, credentials.
    let date = backup_date(&run, &opts.file);
    let result = replace(
        &mut run,
        &db,
        &site,
        clock,
        (&bytes, &dump, other_site),
        version_before,
        (&mark, &undo, &date),
    );
    rec.outcome = Some(match &result {
        Ok(()) => "restored".into(),
        Err(s) => s.outcome.into(),
    });
    let saved = put_record(&mut run, &rec);
    if rec.outcome.as_deref() != Some("failed") {
        let event = Event::new(
            EventKind::Migration,
            request_id("restore", cx.now_ms),
            at_ms(cx),
        )
        .subject(&format!(
            "database restored from {shown} {} (undo: bookmark {mark})",
            rec.outcome.as_deref().unwrap_or("-")
        ));
        log_events(&mut run, &db, &[event]);
    }
    if let Err(s) = result {
        if let Err(e) = saved {
            let _ = writeln!(run.out, "{}", cx.text.error_line(e.code, &e.message));
        }
        return Err(s.failure);
    }
    saved?;
    notes::restored(&mut run, &db, (shown, undo), other_site);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_site_id_and_migrations_in_either_insert_form() {
        let text = "PRAGMA defer_foreign_keys=TRUE;\n\
            CREATE TABLE IF NOT EXISTS \"d1_migrations\"(\n id INTEGER PRIMARY KEY, name TEXT \
            UNIQUE, applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL);\n\
            INSERT INTO \"d1_migrations\" VALUES(1,'0001_init.sql','2026-11-01 08:00:00');\n\
            INSERT INTO d1_migrations (applied_at, name, id) VALUES ('x', '0002_a;b.sql', 2);\n\
            CREATE TABLE settings (\n  key TEXT PRIMARY KEY, -- a comment with 'quote\n  \
            value_json TEXT NOT NULL, updated_at INTEGER NOT NULL, PRIMARY KEY (key));\n\
            INSERT INTO \"settings\" VALUES('origin','\"https://a.b\"',1),\
            ('site_id','\"ab''c\"',1);\n\
            CREATE TRIGGER t AFTER INSERT ON settings BEGIN \
              INSERT INTO settings VALUES('site_id','\"no\"',1); END;\n\
            /* INSERT INTO settings VALUES('site_id','\"no\"',1); */\n\
            -- rows \"d1_migrations\" 2\n-- rows \"settings\" 2\n-- end of plumblog dump\n";
        let d = parse(text).unwrap();
        assert_eq!(
            d.counts,
            [
                ("d1_migrations".to_string(), 2),
                ("settings".to_string(), 2)
            ]
        );
        assert_eq!(d.migrations, ["0001_init.sql", "0002_a;b.sql"]);
        assert_eq!(d.site_id.as_deref(), Some("\"ab'c\""));
    }

    #[test]
    fn refuses_what_is_not_a_backup() {
        assert_eq!(parse("hello"), Err(Reason::NoMigrationsTable));
        assert_eq!(
            parse("CREATE TABLE d1_migrations (id, name, applied_at);"),
            Err(Reason::NoSettingsTable)
        );
        assert_eq!(
            parse("INSERT INTO settings VALUES('a','b',1);"),
            Err(Reason::RowBeforeTable)
        );
        assert_eq!(
            parse("CREATE TABLE settings (key, value_json); INSERT INTO settings VALUES('a"),
            Err(Reason::Unterminated)
        );
        assert_eq!(
            parse(
                "CREATE TABLE d1_migrations (id, name); CREATE TABLE settings (key, value_json);\
                 INSERT INTO d1_migrations VALUES(1, 2);"
            ),
            Err(Reason::RowUnreadable)
        );
        // A cut file: everything but the row counts at the end.
        assert_eq!(
            parse(
                "CREATE TABLE d1_migrations (id, name); CREATE TABLE settings (key, value_json);"
            ),
            Err(Reason::NoRowCounts)
        );
    }

    #[test]
    fn dates_come_from_backup_names_only() {
        assert_eq!(
            date_from_name("20261101T080000Z-plumblog.sql").as_deref(),
            Some("2026-11-01T08:00:00Z")
        );
        assert_eq!(date_from_name("backup.sql"), None);
        assert_eq!(date_from_name("2026110xT080000Z-a.sql"), None);
        assert_eq!(date_from_name("20261101T080000Z.sql"), None);
    }

    #[test]
    fn self_pruning_tables_exist() {
        let schema: String = crate::migrations::bundled()
            .into_iter()
            .map(|m| m.sql)
            .collect();
        for t in SELF_PRUNING {
            assert!(
                schema.contains(&format!("TABLE {t} ("))
                    || schema.contains(&format!("EXISTS {t} (")),
                "{t}"
            );
        }
    }

    #[test]
    fn names_are_quoted() {
        assert_eq!(ident("a\"b"), "\"a\"\"b\"");
    }
}
