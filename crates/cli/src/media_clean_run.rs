//! `blog media clean`: strips the items uploaded before anonymity mode
//! (docs/decisions/2026-12-09-media-clean-cli.md; the run is the one of
//! docs/decisions/2026-12-06-clean-existing-media.md, "The CLI's run"). It keeps no local state:
//! what is left is read from D1 (`media.stripped = 0`) on every run, so a run cut short is
//! finished by running it again.
//!
//! Order: refuse unless the mode is on; read what is left; estimate; stop there without
//! `--yes`; back up and check the backup holds every file the run touches; then per batch stage
//! each part and commit; then trash (waiting while old keys are too young) and one discard pass
//! for spare copies. With nothing left to clean but old keys queued or spare copies in R2 (a run
//! cut during its trash), only the trash and discard run.

use crate::admin;
use crate::backup::{self, MANIFEST, Manifest, row_keys};
use crate::cloudflare::Client;
use crate::d1::{self, Database};
use crate::deploy::{self, Lock, Site};
use crate::dump;
use crate::media_clean::commit::{self, Watch};
use crate::media_clean::r2;
use crate::media_clean::sql::{CLEAN_PREFIX, LEFT_SQL, cost_sql, rows_per_batch};
use crate::media_clean::stage::{self, Outcome, Staged};
use crate::media_clean::sweep::{self, Spare};
use crate::media_clean::{CleanError, Ctx, Options, internal};
use crate::setup::{Context, Failure, Run, printable};
use crate::text::{Code, Text};
use crate::token;
use plumblog_i18n::{Key, key};
use plumblog_model::api::{
    ANONYMITY_SETTING, CLEAN_TRASH_MIN_AGE_MS, MAX_CLEAN_COMMIT_ITEMS, MAX_CLEAN_COMMIT_OBJECTS,
    UPLOAD_DAILY_BYTES_SETTING,
};
use plumblog_model::plan::{PLAN_SETTING, Plan};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Write;
use std::time::Duration;

mod report;
use report::{counted, estimate, num, stopped};

/// Added to every trash wait, for the clocks of this machine and D1's.
const WAIT_MARGIN_MS: i64 = 5_000;
/// Young answers waited out before the run leaves the rest to a re-run.
const MAX_YOUNG_WAITS: usize = 5;
/// Trash passes at most in one run (each deletes up to 100 keys).
const MAX_TRASH_CALLS: usize = 1_000;
/// Media rows read per D1 query.
const PAGE: usize = 100;
/// Mismatched files named in the error.
const MISMATCH_SHOWN: usize = 5;

/// What the run calls between steps; tests replace the clock, the sleep and add hooks.
pub struct Hooks<'a> {
    /// After the read of what is left, before the estimate and the backup.
    pub after_read: &'a dyn Fn(),
    /// After a commit batch landed, before its copies are checked again, with its new keys.
    pub after_batch: &'a dyn Fn(&[String]),
    /// After each commit that landed.
    pub after_commit: &'a dyn Fn(),
    pub sleep: &'a dyn Fn(Duration),
    /// Unix time in ms: the commit's `at`, the trash's age and the upload cap's day.
    pub now_ms: &'a dyn Fn() -> i64,
}

fn nothing() {}
fn no_keys(_: &[String]) {}

impl Hooks<'static> {
    /// The command's: no hooks, the real clock and sleep.
    #[must_use]
    pub fn real() -> Self {
        Self {
            after_read: &nothing,
            after_batch: &no_keys,
            after_commit: &nothing,
            sleep: &std::thread::sleep,
            now_ms: &crate::media_clean::now_ms,
        }
    }
}

/// What a run did, in items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub cleaned: usize,
    /// Marked clean already when staged.
    pub already: usize,
    /// Dropped for a conflict, or deleted meanwhile; a re-run tries again.
    pub skipped: usize,
    /// Not clean when the run ended.
    pub left: usize,
}

struct File {
    key: String,
    bytes: u64,
}

/// One item left: its original first, then its sizes in `variants_json` order.
struct Item {
    id: i64,
    files: Vec<File>,
}

/// Item indexes per commit: greedy in id order within both caps (items and files). An item with
/// more files than one commit takes goes alone.
fn batches(items: &[Item]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut files = 0;
    for (i, item) in items.iter().enumerate() {
        let n = item.files.len();
        match out.last_mut() {
            Some(b)
                if b.len() < MAX_CLEAN_COMMIT_ITEMS && files + n <= MAX_CLEAN_COMMIT_OBJECTS =>
            {
                b.push(i);
                files += n;
            }
            _ => {
                out.push(vec![i]);
                files = n;
            }
        }
    }
    out
}

fn fail(text: &Text, code: Code, k: Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, text, k, args)
}

fn read_items(run: &Run, db: &Database) -> Result<Vec<Item>, Failure> {
    let text = run.cx.text;
    let mut items = Vec::new();
    let mut after = 0_i64;
    loop {
        let rows = db
            .rows(LEFT_SQL, &[&after.to_string(), &PAGE.to_string()])
            .map_err(|e| run.api(&e))?;
        for row in &rows {
            let id = row
                .get("id")
                .and_then(Value::as_i64)
                .ok_or_else(|| internal(text, "a media row without id"))?;
            let keys = row_keys(row).map_err(|r| {
                fail(
                    text,
                    Code::MediaCleanRowInvalid,
                    key!("cli.error.media_clean_row_invalid"),
                    &[("id", id.to_string()), ("reason", r.render(text))],
                )
            })?;
            items.push(Item {
                id,
                files: keys
                    .into_iter()
                    .map(|k| File {
                        key: k.key,
                        bytes: k.bytes,
                    })
                    .collect(),
            });
            after = id;
        }
        if rows.len() < PAGE {
            return Ok(items);
        }
    }
}

/// Every file the run touches must be in the backup's manifest with the size D1 gave, before
/// anything changes.
fn check_manifest(run: &Run, dir: &str, items: &[Item]) -> Result<String, Failure> {
    let text = run.cx.text;
    let root = run.cx.dir.join(dir).join("media");
    let shown = root.display().to_string();
    let manifest: Manifest = std::fs::read_to_string(root.join(MANIFEST))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let total: usize = items.iter().map(|i| i.files.len()).sum();
    let mut found = 0;
    let mut bad = Vec::new();
    for f in items.iter().flat_map(|i| &i.files) {
        let k = printable(&f.key);
        match manifest.objects.get(&f.key) {
            Some(e) if e.bytes == f.bytes => found += 1,
            Some(e) => bad.push(text.t(
                key!("cli.media_clean.mismatch_size"),
                &[
                    ("key", k),
                    ("backup", text.bytes(e.bytes)),
                    ("database", text.bytes(f.bytes)),
                ],
            )),
            None => bad.push(text.t(key!("cli.media_clean.mismatch_missing"), &[("key", k)])),
        }
    }
    if found == total && bad.is_empty() {
        return Ok(shown);
    }
    let mut list = bad
        .iter()
        .take(MISMATCH_SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if bad.len() > MISMATCH_SHOWN {
        list = text.t(
            key!("cli.backup.missing_more"),
            &[
                ("list", list),
                ("more", (bad.len() - MISMATCH_SHOWN).to_string()),
            ],
        );
    }
    Err(fail(
        text,
        Code::MediaCleanBackupMismatch,
        key!("cli.error.media_clean_backup_mismatch"),
        &[
            ("path", shown),
            ("found", num(text, found)),
            ("total", num(text, total)),
            ("list", list),
        ],
    ))
}

/// Trash passes until done, waiting while keys are too young to delete.
fn trash(
    run: &mut Run,
    cx: &Ctx,
    hooks: &Hooks,
    last_commit: Option<i64>,
) -> Result<usize, CleanError> {
    let mut deleted = 0;
    let mut waits = 0;
    for _ in 0..MAX_TRASH_CALLS {
        let t = sweep::trash_pass(cx)?;
        deleted += t.deleted.len();
        if !t.failed.is_empty() {
            let args = counted(run.cx.text, t.failed.len());
            run.line(key!("cli.media_clean.trash_failed"), &args);
        }
        if t.more {
            continue;
        }
        if t.young.is_empty() {
            return Ok(deleted);
        }
        if waits == MAX_YOUNG_WAITS {
            break;
        }
        // The youngest key of this run was queued by its last commit; after the first wait,
        // a key still young was queued by someone else: wait the whole age again.
        let now = (hooks.now_ms)();
        let wait = match last_commit {
            Some(at) if waits == 0 => at + CLEAN_TRASH_MIN_AGE_MS + WAIT_MARGIN_MS - now,
            _ => CLEAN_TRASH_MIN_AGE_MS + WAIT_MARGIN_MS,
        }
        .max(WAIT_MARGIN_MS);
        waits += 1;
        run.line(
            key!("cli.media_clean.trash_wait"),
            &[("secs", (wait / 1000).to_string())],
        );
        (hooks.sleep)(Duration::from_millis(u64::try_from(wait).unwrap_or(0)));
    }
    run.line(key!("cli.media_clean.trash_left"), &[]);
    Ok(deleted)
}

/// Every key a media row names: `r2_key`, then each size's `key`. Needs no sizes in bytes (unlike
/// [`row_keys`], which a backup uses), and keeps `r2_key` when the sizes cannot be read: its stem
/// still covers them.
fn named_keys(row: &serde_json::Map<String, Value>) -> Vec<String> {
    let mut keys: Vec<String> = row
        .get("r2_key")
        .and_then(Value::as_str)
        .map(str::to_string)
        .into_iter()
        .collect();
    let variants = row
        .get("variants_json")
        .and_then(Value::as_str)
        .and_then(|j| serde_json::from_str::<Value>(j).ok());
    if let Some(Value::Array(vs)) = variants {
        keys.extend(
            vs.iter()
                .filter_map(|v| v.get("key").and_then(Value::as_str))
                .map(str::to_string),
        );
    }
    keys
}

/// Spare copies: `own` (this run's staged copies no commit took) and any `media-clean/` object
/// in R2 that no row names (copies of an interrupted run), minus keys and stems rows name now.
/// The discard reads the references again right before it deletes.
fn spare_keys(run: &mut Run, site: &Site, db: &Database, own: &[String]) -> Vec<Spare> {
    let mut found: std::collections::BTreeMap<String, Option<String>> =
        own.iter().map(|k| (k.clone(), None)).collect();
    match r2::list(run.client, site, CLEAN_PREFIX) {
        Ok(objects) => found.extend(objects.iter().filter_map(|o| {
            let key = o.get("key").and_then(Value::as_str)?.to_string();
            Some((key, r2::head_of(o).and_then(|h| h.modified)))
        })),
        Err(e) => {
            let error = e.message(run.cx.text);
            run.line(
                key!("cli.media_clean.discard_list_failed"),
                &[("error", error)],
            );
        }
    }
    // If the keys rows use cannot be read, nothing is sent: a live copy wrongly sent would only
    // be saved by the discard's own check.
    let used = match db.rows(
        "SELECT r2_key, variants_json FROM media WHERE r2_key LIKE 'media-clean/%'",
        &[],
    ) {
        Ok(rows) => rows,
        Err(e) => {
            let error = e.message(run.cx.text);
            run.line(
                key!("cli.media_clean.discard_rows_failed"),
                &[("error", error)],
            );
            return Vec::new();
        }
    };
    let used_keys: BTreeSet<String> = used.iter().flat_map(named_keys).collect();
    let used_stems: BTreeSet<&str> = used_keys.iter().filter_map(|k| last_stem(k)).collect();
    found
        .into_iter()
        .filter(|(k, _)| {
            !used_keys.contains(k) && last_stem(k).is_none_or(|s| !used_stems.contains(s))
        })
        .map(|(key, modified)| Spare { key, modified })
        .collect()
}

/// The 16-hex stem of a staged copy's file name (`<stem>.<ext>` or `<stem>-<w>-<sha>.<ext>`).
fn last_stem(key: &str) -> Option<&str> {
    key.rsplit('/').next().and_then(|n| n.get(..16))
}

/// What a run has to do.
enum Work {
    /// Nothing to clean and nothing an earlier run left.
    Nothing,
    /// Nothing to clean, but an earlier run left old keys queued for the trash (`old`) or spare
    /// copies in R2: only the trash and discard run.
    Finish { old: usize, spare: Vec<Spare> },
    /// Items to clean.
    Clean { items: Vec<Item> },
}

/// Refuses unless anonymity mode is on; reads what is left and the daily upload cap. With
/// nothing left, looks for what an earlier run left (read from D1 and R2).
fn prepare(run: &mut Run, site: &Site, db: &Database) -> Result<(Work, i64), Failure> {
    let text = run.cx.text;
    let settings = d1::settings(
        db,
        &[ANONYMITY_SETTING, PLAN_SETTING, UPLOAD_DAILY_BYTES_SETTING],
    )
    .map_err(|e| run.api(&e))?;
    let get = |k: &str| {
        settings
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    };
    if !plumblog_store::anonymity::is_on(get(ANONYMITY_SETTING)) {
        return Err(fail(
            text,
            Code::MediaCleanAnonymityOff,
            key!("cli.error.media_clean_anonymity_off"),
            &[],
        ));
    }
    let plan = Plan::from_value_json(get(PLAN_SETTING));
    let cap = get(UPLOAD_DAILY_BYTES_SETTING)
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(plan.limits().upload_daily_bytes);
    let items = read_items(run, db)?;
    // Files and videos are never cleaned (their author or location cannot be removed): say so.
    let count = |sql: &str| -> Result<usize, Failure> {
        let n = db
            .rows(sql, &[])
            .map_err(|e| Failure::api(&e, text))?
            .first()
            .and_then(|r| r.get("n"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        Ok(usize::try_from(n).unwrap_or(usize::MAX))
    };
    let kept = count("SELECT COUNT(*) AS n FROM media WHERE kind <> 'picture'")?;
    if kept > 0 {
        run.line(key!("cli.media_clean.files_kept"), &counted(text, kept));
    }
    if !items.is_empty() {
        return Ok((Work::Clean { items }, cap));
    }
    let old = count("SELECT COUNT(*) AS n FROM media_trash")?;
    let spare = spare_keys(run, site, db, &[]);
    if old == 0 && spare.is_empty() {
        run.line(key!("cli.media_clean.nothing"), &[]);
        return Ok((Work::Nothing, cap));
    }
    Ok((Work::Finish { old, spare }, cap))
}

fn unconfirmed(text: &Text) -> Failure {
    fail(
        text,
        Code::MediaCleanUnconfirmed,
        key!("cli.error.media_clean_unconfirmed"),
        &[],
    )
}

/// Finishes an earlier run: trash until done, then discard. No estimate and no backup: trash
/// deletes only old keys no row names, which the earlier run's backup holds (it checked them
/// before its first stage), and a new backup copies only files rows name, so it would hold
/// none of them; discard deletes only copies no row uses.
fn finish_earlier(
    run: &mut Run,
    cx: &Ctx,
    env: &Env,
    old: usize,
    spare: &[Spare],
) -> Result<Summary, Failure> {
    let text = run.cx.text;
    let old_text = text.t(key!("cli.media_clean.old_files"), &counted(text, old));
    let spare_text = text.t(
        key!("cli.media_clean.spare_copies"),
        &counted(text, spare.len()),
    );
    run.line(
        key!("cli.media_clean.finish_earlier"),
        &[("old", old_text), ("spare", spare_text)],
    );
    if !env.opts.yes {
        return Err(unconfirmed(text));
    }
    match finish(run, cx, env, None, spare) {
        Some(e) => Err(stopped(text, &e, 0, 0)),
        None => Ok(Summary::default()),
    }
}

/// What every step after the read needs.
struct Env<'e, 'h> {
    opts: &'e Options,
    hooks: &'e Hooks<'h>,
}

/// D1 rows one batch reads, from one read of the tables a commit scans.
fn cost_estimate(
    run: &mut Run,
    cx: &Ctx,
    items: &[Item],
    n_batches: usize,
) -> Result<i64, Failure> {
    let tables = dump::table_rows(cx.db).map_err(|e| run.api(&e))?;
    let row = cx
        .rows(&cost_sql(), &[])
        .map_err(|e| stopped(run.cx.text, &e, 0, items.len()))?;
    let n = |k: &str| {
        row.first()
            .and_then(|r| r.get(k))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let left = i64::try_from(items.len()).unwrap_or(i64::MAX);
    let objects: usize = items.iter().map(|i| i.files.len()).sum();
    let per_batch = rows_per_batch(
        n("scans"),
        left,
        i64::try_from(objects).unwrap_or(i64::MAX),
        n("refs"),
    );
    let bytes: u64 = items.iter().flat_map(|i| &i.files).map(|f| f.bytes).sum();
    estimate(
        run,
        &report::Shape {
            items: items.len(),
            files: objects,
            bytes,
            refs: usize::try_from(n("refs")).unwrap_or(0),
        },
        n_batches,
        per_batch,
        &tables,
        cx.cap,
        &backup::folder(None),
    );
    Ok(per_batch)
}

/// `blog media clean`. Progress goes to `out`.
///
/// # Errors
/// [`Failure`] with a stable code: `media_clean.anonymity_off`, `media_clean.unconfirmed`
/// (estimate shown, no `--yes`), `media_clean.backup_mismatch`, `media_clean.stopped` (a daily
/// limit: done and left in the message, run again after the reset), Cloudflare's error, or one
/// of the clean's own (`media_clean.unreadable`, `.copy_mismatch`, `.missing`, `.unrecovered`).
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
    opts: &Options,
    hooks: &Hooks,
) -> Result<Summary, Failure> {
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
    let text = cx.text;
    let db = Database::new(client, site.db_id.clone());
    admin::check_ours(&run, &site.worker, &db)?;
    let env = Env { opts, hooks };
    let (work, cap) = prepare(&mut run, &site, &db)?;
    if matches!(work, Work::Nothing) {
        return Ok(Summary::default());
    }
    let owner = token::clean_owner(&run, &db, opts.login.as_deref())?;
    let ccx = Ctx {
        client,
        site: &site,
        db: &db,
        now_ms: hooks.now_ms,
        cap,
        owner,
    };
    let items = match work {
        Work::Nothing => return Ok(Summary::default()),
        Work::Finish { old, spare } => return finish_earlier(&mut run, &ccx, &env, old, &spare),
        Work::Clean { items } => items,
    };
    (hooks.after_read)();
    let groups = batches(&items);
    let per_batch = cost_estimate(&mut run, &ccx, &items, groups.len())?;
    if !opts.yes {
        return Err(unconfirmed(text));
    }
    let dir = backup::locked(&mut run, &site, &backup::Options::default())?;
    let shown = check_manifest(&run, &dir, &items)?;
    let files: usize = items.iter().map(|i| i.files.len()).sum();
    let mut args = counted(text, files).to_vec();
    args.push(("path", shown));
    run.line(key!("cli.media_clean.backup_checked"), &args);

    let p = clean_batches(&mut run, &ccx, &env, &items, &groups);
    report::d1_total(&mut run, &p, per_batch);
    // Old files and spare copies, unless D1 is spent for the day (those calls would be refused
    // too) or the run stopped in another way.
    let spare: Vec<Spare> = if matches!(p.stop, None | Some(CleanError::DailyQuota)) {
        spare_keys(&mut run, &site, &db, &p.spare)
    } else {
        Vec::new()
    };
    let later = if matches!(p.stop, None | Some(CleanError::DailyQuota)) {
        finish(&mut run, &ccx, &env, p.last_commit, &spare)
    } else {
        None
    };
    let sum = p.sum;
    if let Some(e) = p.stop.or(later) {
        return Err(stopped(text, &e, sum.cleaned, sum.left));
    }
    run.line(
        key!("cli.media_clean.done"),
        &[
            ("cleaned", num(text, sum.cleaned)),
            ("already", num(text, sum.already)),
            ("skipped", num(text, sum.skipped)),
        ],
    );
    if sum.skipped > 0 {
        run.line(key!("cli.media_clean.done_retry"), &[]);
    }
    Ok(sum)
}

/// What the batches came to.
pub(crate) struct Progress {
    sum: Summary,
    /// D1's own count over every commit of the run.
    pub(crate) d1_read: u64,
    pub(crate) d1_written: u64,
    /// Commits that landed, and those among them whose reply carried D1's numbers.
    pub(crate) committed: usize,
    pub(crate) measured: usize,
    /// Staged copies no commit took, for the discard.
    spare: Vec<String>,
    last_commit: Option<i64>,
    /// The error that stopped the batches, if one did.
    stop: Option<CleanError>,
}

/// Stages every item of one batch; the items ready to commit, or the error that stops the run.
fn stage_batch(
    run: &mut Run,
    cx: &Ctx,
    items: &[Item],
    group: &[usize],
    p: &mut Progress,
) -> Result<Vec<(Staged, Vec<String>)>, CleanError> {
    let mut ready = Vec::new();
    for &i in group {
        let id = items[i].id;
        match stage::stage_item(cx, id) {
            Outcome::Ready(s, keys) => ready.push((*s, keys)),
            Outcome::Clean(keys) => {
                p.sum.already += 1;
                p.spare.extend(keys);
                run.line(
                    key!("cli.media_clean.already_clean"),
                    &[("id", id.to_string())],
                );
            }
            Outcome::Gone(keys) => {
                p.sum.skipped += 1;
                p.spare.extend(keys);
                run.line(key!("cli.media_clean.gone"), &[("id", id.to_string())]);
            }
            Outcome::Failed(e, keys) => {
                p.spare.extend(keys);
                p.spare
                    .extend(ready.into_iter().flat_map(|r: (Staged, _)| r.1));
                return Err(e);
            }
        }
    }
    Ok(ready)
}

/// Per batch: stage each part of each item, then commit; an item the commit names in a
/// conflict is dropped and the rest sent again (the commit is all or nothing).
fn clean_batches(
    run: &mut Run,
    cx: &Ctx,
    env: &Env,
    items: &[Item],
    groups: &[Vec<usize>],
) -> Progress {
    let hooks = env.hooks;
    let mut p = Progress {
        sum: Summary::default(),
        d1_read: 0,
        d1_written: 0,
        committed: 0,
        measured: 0,
        spare: Vec::new(),
        last_commit: None,
        stop: None,
    };
    let watch = Watch {
        after_batch: hooks.after_batch,
    };
    'batches: for (n, group) in groups.iter().enumerate() {
        let mut ready = match stage_batch(run, cx, items, group, &mut p) {
            Ok(r) => r,
            Err(e) => {
                p.stop = Some(e);
                break;
            }
        };
        while !ready.is_empty() {
            let refs: Vec<&Staged> = ready.iter().map(|r| &r.0).collect();
            match commit::commit(cx, &refs, &watch) {
                Ok(landed) => {
                    p.committed += 1;
                    p.sum.cleaned += ready.len();
                    p.last_commit = Some((hooks.now_ms)());
                    let left = items.len() - p.sum.cleaned - p.sum.already;
                    report::batch_done(run, &mut p, landed.rows, (n + 1, groups.len(), left));
                    (hooks.after_commit)();
                    break;
                }
                Err(CleanError::Conflict { media_id })
                    if ready.iter().any(|r| r.0.row.id == media_id) =>
                {
                    let at = ready
                        .iter()
                        .position(|r| r.0.row.id == media_id)
                        .unwrap_or(0);
                    let (_, keys) = ready.remove(at);
                    p.spare.extend(keys);
                    p.sum.skipped += 1;
                    run.line(
                        key!("cli.media_clean.conflict"),
                        &[("id", media_id.to_string())],
                    );
                }
                Err(e) => {
                    p.spare.extend(ready.into_iter().flat_map(|r| r.1));
                    p.stop = Some(e);
                    break 'batches;
                }
            }
        }
    }
    p.sum.left = items.len() - p.sum.cleaned - p.sum.already;
    p
}

/// Trash until done, then one discard pass. An error is returned to report, not raised.
fn finish(
    run: &mut Run,
    cx: &Ctx,
    env: &Env,
    last_commit: Option<i64>,
    spare: &[Spare],
) -> Option<CleanError> {
    let deleted = match trash(run, cx, env.hooks, last_commit) {
        Ok(n) => n,
        Err(e) => return Some(e),
    };
    run.line(
        key!("cli.media_clean.trash_done"),
        &counted(run.cx.text, deleted),
    );
    if spare.is_empty() {
        return None;
    }
    match sweep::discard(cx, spare) {
        Ok(d) => {
            run.line(
                key!("cli.media_clean.discard_done"),
                &[
                    ("deleted", num(run.cx.text, d.deleted)),
                    ("young", num(run.cx.text, d.young)),
                ],
            );
            if d.young > 0 {
                run.line(key!("cli.media_clean.discard_young"), &[]);
            }
            None
        }
        Err(e) => Some(e),
    }
}

#[cfg(test)]
mod tests {
    use super::{File, Item, batches};

    fn item(id: i64, sizes: usize) -> Item {
        Item {
            id,
            files: (0..=sizes)
                .map(|i| File {
                    key: format!("media/{id}/{i}"),
                    bytes: 1,
                })
                .collect(),
        }
    }

    #[test]
    fn batches_pack_greedily_within_both_caps() {
        let originals: Vec<Item> = (1..=7).map(|i| item(i, 0)).collect();
        assert_eq!(batches(&originals), vec![vec![0, 1, 2, 3, 4, 5], vec![6]]);
        let sized: Vec<Item> = (1..=3).map(|i| item(i, 8)).collect();
        assert_eq!(batches(&sized), vec![vec![0, 1], vec![2]]);
        // 9 + 1 + 8 = 18 files fit; the next original does not.
        let mixed = vec![item(1, 8), item(2, 0), item(3, 7), item(4, 0)];
        assert_eq!(batches(&mixed), vec![vec![0, 1, 2], vec![3]]);
        assert!(batches(&[]).is_empty());
    }
}
