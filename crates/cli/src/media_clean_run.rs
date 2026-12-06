//! `blog media clean`: strips the items uploaded before anonymity mode, through the site's
//! clean routes (docs/decisions/2026-12-06-clean-existing-media.md, "The CLI's run"). It keeps
//! no local state: what is left is read from D1 (`media.stripped = 0`) on every run, so a run
//! cut short is finished by running it again.
//!
//! Order: refuse unless the mode is on; read what is left; estimate (one `cost=true` status
//! call); stop there without `--yes`; back up and check the backup holds every file the run
//! touches; then per batch stage each part and commit; then trash (waiting while old keys are
//! too young) and one discard pass for spare copies. With nothing left to clean but old keys
//! queued or spare copies in R2 (a run cut during its trash), only the trash and discard run.

use crate::admin;
use crate::backup::{self, MANIFEST, Manifest, row_keys};
use crate::cloudflare::{Call, Client, Endpoint};
use crate::d1::{self, Database};
use crate::deploy::{self, Lock, Site};
use crate::dump;
use crate::media_clean::{Options, Revoker, Session, install_ctrl_c, internal, site_failure};
use crate::setup::{Context, Failure, Run, printable};
use crate::site_api::{SiteApi, SiteError};
use crate::text::{Code, Text};
use plumblog_i18n::{Key, key};
use plumblog_model::api::MEDIA_CLEAN_PREFIX as CLEAN_PREFIX;
use plumblog_model::api::{
    ANONYMITY_SETTING, CLEAN_TRASH_MIN_AGE_MS, MAX_CLEAN_COMMIT_ITEMS, MAX_CLEAN_COMMIT_OBJECTS,
    MAX_CLEAN_DISCARD_KEYS, MAX_CLEAN_TRASH_HEADS, UPLOAD_DAILY_BYTES_SETTING,
};
use plumblog_model::plan::{FREE, PLAN_SETTING, Plan};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Write;
use std::time::Duration;

/// Added to every trash wait, for the clocks of this machine and the Worker.
const WAIT_MARGIN_MS: i64 = 5_000;
/// Young answers waited out before the run leaves the rest to a re-run.
const MAX_YOUNG_WAITS: usize = 5;
/// Trash calls at most in one run (each deletes up to 100 keys).
const MAX_TRASH_CALLS: usize = 1_000;
/// A token is swapped for a new one this long after its mint (it works for an hour).
const TOKEN_SWAP_MS: i64 = 50 * 60 * 1000;
/// Old keys one trash call deletes, about: the Worker HEADs at most [`MAX_CLEAN_TRASH_HEADS`]
/// files the items use now before deleting, and an item has about as many old keys as current
/// files.
const TRASH_KEYS_PER_CALL: usize = MAX_CLEAN_TRASH_HEADS;
/// `api.rate_limited` answers waited out per call.
const RATE_TRIES: usize = 3;
/// Wait when a rate limit answer has no `Retry-After`.
const RATE_WAIT_S: u64 = 60;
/// Media rows read per D1 query.
const PAGE: usize = 100;
/// Mismatched files named in the error.
const MISMATCH_SHOWN: usize = 5;

/// What the run calls between steps; tests replace the clock, the sleep and add hooks.
pub struct Hooks<'a> {
    /// After each mint (tests simulate Ctrl-C with [`Revoker::interrupt`]).
    pub after_mint: &'a dyn Fn(&Revoker),
    /// After the read of what is left, before the estimate and the backup.
    pub after_read: &'a dyn Fn(),
    /// After each commit that landed.
    pub after_commit: &'a dyn Fn(&Revoker),
    pub sleep: &'a dyn Fn(Duration),
    /// Unix time in ms, read when the token is minted and while waiting on the trash.
    pub now_ms: &'a dyn Fn() -> i64,
}

fn no_revoker(_: &Revoker) {}
fn nothing() {}

impl Hooks<'static> {
    /// The command's: no hooks, the real clock and sleep.
    #[must_use]
    pub fn real() -> Self {
        Self {
            after_mint: &no_revoker,
            after_read: &nothing,
            after_commit: &no_revoker,
            sleep: &std::thread::sleep,
            now_ms: &crate::media_clean::now_ms,
        }
    }
}

/// What a run did, in items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub cleaned: usize,
    /// The site said clean when staged (nothing to strip).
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
/// more files than one commit takes goes alone, and the Worker's 413 says so.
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
        // The server sets `stripped` (uploads made in the mode, and commits); nothing else
        // decides what is clean.
        let sql = format!(
            "SELECT id, r2_key, bytes, variants_json FROM media \
             WHERE stripped = 0 AND kind = 'picture' AND id > {after} ORDER BY id LIMIT {PAGE}"
        );
        let rows = db.rows(&sql, &[]).map_err(|e| run.api(&e))?;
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

/// What every step after the read needs.
struct Env<'e, 'h> {
    site: &'e Site,
    db: &'e Database<'e>,
    opts: &'e Options,
    hooks: &'e Hooks<'h>,
}

/// The open session, swapped for a new one when its token nears the end of its hour.
fn session<'s>(
    slot: &'s mut Option<Session>,
    run: &mut Run,
    env: &Env,
) -> Result<&'s Session, Failure> {
    let hooks = env.hooks;
    let now = (hooks.now_ms)();
    if slot
        .as_ref()
        .is_some_and(|s| now - s.minted_at >= TOKEN_SWAP_MS)
        && let Some(old) = slot.take()
    {
        let _ = old.finish(run.out);
    }
    if slot.is_none() {
        let s = Session::open(run, env.site, env.db, env.opts, now)?;
        (hooks.after_mint)(&s.revoker);
        *slot = Some(s);
    }
    slot.as_ref()
        .ok_or_else(|| internal(run.cx.text, "no session"))
}

/// One call, waiting out `api.rate_limited` a few times (it is refused before anything runs).
fn call(
    run: &mut Run,
    hooks: &Hooks,
    f: &dyn Fn() -> Result<Value, SiteError>,
) -> Result<Value, SiteError> {
    let mut tries = 0;
    loop {
        match f() {
            Err(SiteError::RateLimited { retry_after }) if tries < RATE_TRIES => {
                tries += 1;
                let secs = retry_after.unwrap_or(RATE_WAIT_S).clamp(1, 600);
                run.line(
                    key!("cli.media_clean.rate_wait"),
                    &[("secs", secs.to_string())],
                );
                (hooks.sleep)(Duration::from_secs(secs));
            }
            r => return r,
        }
    }
}

fn strings(v: &Value, name: &str) -> Vec<String> {
    v.get(name)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn bad_reply(what: &str) -> SiteError {
    SiteError::BadReply {
        status: 200,
        excerpt: format!("no {what}"),
    }
}

/// What staging one item came to. Every variant carries the keys staged so far, so the end of
/// the run can discard copies no commit took.
enum Staged {
    /// The commit body's entry.
    Ready(Value, Vec<String>),
    /// The site said clean: nothing to strip.
    Clean(Vec<String>),
    /// 404: the item was deleted meanwhile.
    Gone(Vec<String>),
    /// Any other error: the run stops.
    Failed(SiteError, Vec<String>),
}

fn stage_item(run: &mut Run, hooks: &Hooks, api: &SiteApi, item: &Item) -> Staged {
    let path = format!("/api/v1/media/{}/clean/stage", item.id);
    let mut keys = Vec::new();
    let mut original = Value::Null;
    let mut stem = String::new();
    let mut variants = Vec::new();
    for i in 0..item.files.len() {
        let body = if i == 0 {
            json!({"part": "original"})
        } else {
            json!({"part": i - 1, "stem": stem})
        };
        let v = match call(run, hooks, &|| api.post(&path, Some(&body))) {
            Ok(v) => v,
            Err(SiteError::Refused { status: 404, .. }) => return Staged::Gone(keys),
            Err(e) => return Staged::Failed(e, keys),
        };
        if v.get("clean").and_then(Value::as_bool) == Some(true) {
            return Staged::Clean(keys);
        }
        let (Some(key), Some(bytes)) = (
            v.get("key").and_then(Value::as_str),
            v.get("bytes").and_then(Value::as_i64),
        ) else {
            return Staged::Failed(bad_reply("key or bytes in the stage answer"), keys);
        };
        keys.push(key.to_string());
        if i == 0 {
            let (Some(s), Some(etag)) = (
                v.get("stem").and_then(Value::as_str),
                v.get("etag").and_then(Value::as_str),
            ) else {
                return Staged::Failed(bad_reply("stem or etag in the stage answer"), keys);
            };
            stem = s.to_string();
            original = json!({"key": key, "bytes": bytes, "etag": etag});
        } else {
            let Some(sha) = v.get("sha256").and_then(Value::as_str) else {
                return Staged::Failed(bad_reply("sha256 in the stage answer"), keys);
            };
            variants.push(json!({"index": i - 1, "key": key, "bytes": bytes, "sha256": sha}));
        }
    }
    Staged::Ready(
        json!({"id": item.id, "stem": stem, "original": original, "variants": variants}),
        keys,
    )
}

/// The failure for an error that stopped the run: a daily limit says done, left and when to
/// run again; anything else is the site's error.
/// `n` with this language's thousands separator.
fn num(text: &Text, n: usize) -> String {
    text.number(n as u64)
}

/// A plural message's arguments: `count` picks the form, `n` is what is shown.
fn counted(text: &Text, n: usize) -> [(&'static str, String); 2] {
    [("count", n.to_string()), ("n", num(text, n))]
}

/// "2026-09-21 16:00 UTC".
fn utc_minute(ms: i64) -> String {
    let iso = deploy::utc(ms).0;
    format!("{} {} UTC", &iso[..10], &iso[11..16])
}

fn stopped(text: &Text, e: &SiteError, done: usize, left: usize) -> Failure {
    let limit = match e {
        SiteError::DailyQuota => key!("cli.media_clean.limit_upload"),
        SiteError::D1DailyLimit { .. } => key!("cli.media_clean.limit_d1"),
        SiteError::DailyWriteLimit => key!("cli.media_clean.limit_write"),
        _ => return site_failure(text, e),
    };
    let mut args = vec![
        ("limit", text.t(limit, &[])),
        ("done", num(text, done)),
        ("left", num(text, left)),
    ];
    // The upload cap starts over at midnight UTC (the admin says the same); D1 says when.
    let at = match e {
        SiteError::D1DailyLimit {
            resets_at: Some(at),
        } => Some(utc_minute(*at)),
        SiteError::DailyQuota => Some(text.t(key!("cli.media_clean.midnight_utc"), &[])),
        _ => None,
    };
    let k = if let Some(at) = at {
        args.push(("at", at));
        key!("cli.error.media_clean_stopped_at")
    } else {
        key!("cli.error.media_clean_stopped")
    };
    fail(text, Code::MediaCleanStopped, k, &args)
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

/// D1 rows the run reads besides its batches, from the row counts of the tables a backup dumps.
#[derive(Clone, Copy)]
struct Reads {
    /// The dump reads every row of each table, then the backup's media pass reads `media` again.
    backup: usize,
    /// One COUNT per table (each reads its table), the `cost=true` status (about one batch) and
    /// the read of what is left (one pass over `media`).
    estimate: usize,
    /// Each trash call reads `media` twice (the keys rows use) and the queue; the discard reads
    /// `media` once.
    finish: usize,
}

impl Reads {
    fn new(tables: &[(String, u64)], per_batch: usize, files: usize) -> Self {
        let size = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
        let dumped = tables
            .iter()
            .fold(0_usize, |a, (_, n)| a.saturating_add(size(*n)));
        let media = tables
            .iter()
            .find(|(t, _)| t == "media")
            .map_or(0, |(_, n)| size(*n));
        let calls = files.div_ceil(TRASH_KEYS_PER_CALL).max(1);
        Self {
            backup: dumped.saturating_add(media),
            estimate: dumped.saturating_add(per_batch).saturating_add(media),
            finish: calls
                .saturating_mul(media.saturating_mul(2).saturating_add(files))
                .saturating_add(media),
        }
    }
}

fn estimate(
    run: &mut Run,
    items: &[Item],
    n_batches: usize,
    per_batch: i64,
    tables: &[(String, u64)],
    cap: i64,
    dir: &str,
) {
    let text = run.cx.text;
    let files: usize = items.iter().map(|i| i.files.len()).sum();
    let bytes: u64 = items.iter().flat_map(|i| &i.files).map(|f| f.bytes).sum();
    let per_batch = usize::try_from(per_batch).unwrap_or(0);
    let rows = n_batches.saturating_mul(per_batch);
    let reads = Reads::new(tables, per_batch, files);
    let total = rows
        .saturating_add(reads.backup)
        .saturating_add(reads.estimate)
        .saturating_add(reads.finish);
    let free = usize::try_from(FREE.d1_daily_reads).unwrap_or(usize::MAX);
    let days = total.div_ceil(free);
    let cap_u = u64::try_from(cap.max(1)).unwrap_or(1);
    let upload_days = usize::try_from(bytes.div_ceil(cap_u)).unwrap_or(usize::MAX);
    let files_text = text.t(key!("cli.media_clean.files"), &counted(text, files));
    let mut args = counted(text, items.len()).to_vec();
    args.extend([("files", files_text), ("size", text.bytes(bytes))]);
    run.line(key!("cli.media_clean.estimate_items"), &args);
    let mut args = counted(text, n_batches).to_vec();
    args.extend([
        ("max_items", num(text, MAX_CLEAN_COMMIT_ITEMS)),
        ("max_files", num(text, MAX_CLEAN_COMMIT_OBJECTS)),
    ]);
    run.line(key!("cli.media_clean.estimate_batches"), &args);
    run.line(
        key!("cli.media_clean.estimate_rows"),
        &[
            ("per_batch", num(text, per_batch)),
            ("rows", num(text, rows)),
        ],
    );
    run.line(
        key!("cli.media_clean.estimate_reads"),
        &[
            ("backup", num(text, reads.backup)),
            ("estimate", num(text, reads.estimate)),
            ("finish", num(text, reads.finish)),
            ("total", num(text, total)),
        ],
    );
    let mut args = counted(text, days.max(1)).to_vec();
    args.push(("free", num(text, free)));
    run.line(key!("cli.media_clean.estimate_free"), &args);
    run.line(key!("cli.media_clean.estimate_paid"), &[]);
    let mut args = counted(text, upload_days.max(1)).to_vec();
    args.push(("cap", text.bytes(cap_u)));
    run.line(key!("cli.media_clean.estimate_upload"), &args);
    if days > 1 || upload_days > 1 {
        run.line(key!("cli.media_clean.estimate_days"), &[]);
    }
    run.line(
        key!("cli.media_clean.estimate_backup"),
        &[("dir", dir.to_string())],
    );
}

/// Calls trash until it is done, waiting while it answers keys too young to delete.
fn trash(
    run: &mut Run,
    hooks: &Hooks,
    api: &SiteApi,
    last_commit: Option<i64>,
) -> Result<usize, SiteError> {
    let mut deleted = 0;
    let mut waits = 0;
    for _ in 0..MAX_TRASH_CALLS {
        let v = call(run, hooks, &|| api.post("/api/v1/media/clean/trash", None))?;
        deleted += strings(&v, "deleted").len();
        let failed = strings(&v, "failed").len();
        if failed > 0 {
            let args = counted(run.cx.text, failed);
            run.line(key!("cli.media_clean.trash_failed"), &args);
        }
        if v.get("more").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let young = strings(&v, "young").len();
        if young == 0 {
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

/// The 16-hex stem of a staged copy's file name (`<stem>.<ext>` or `<stem>-<w>-<sha>.<ext>`).
fn stem(key: &str) -> Option<&str> {
    key.rsplit('/').next().and_then(|n| n.get(..16))
}

/// Spare copies: `own` (this run's staged copies no commit took) and any `media-clean/` object
/// in R2 that no row names (copies of an interrupted run), minus keys and stems rows name now.
fn spare_keys(run: &mut Run, site: &Site, db: &Database, own: &[String]) -> Vec<String> {
    let mut keys: BTreeSet<String> = own.iter().cloned().collect();
    let listed = run.client.call_all(
        &Call::new(Endpoint::R2ObjectList)
            .param("bucket_name", site.bucket.clone())
            .query("prefix", CLEAN_PREFIX),
        1000,
        None,
    );
    match listed {
        Ok(objects) => keys.extend(
            objects
                .iter()
                .filter_map(|o| o.get("key").and_then(Value::as_str))
                .map(str::to_string),
        ),
        Err(e) => {
            let error = e.message(run.cx.text);
            run.line(
                key!("cli.media_clean.discard_list_failed"),
                &[("error", error)],
            );
        }
    }
    // Keys and stems rows name now: never sent (the site checks again before deleting). If they
    // cannot be read, nothing is sent: a live copy wrongly sent would only be saved by the site.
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
    let used_stems: BTreeSet<&str> = used_keys.iter().filter_map(|k| stem(k)).collect();
    keys.into_iter()
        .filter(|k| !used_keys.contains(k) && stem(k).is_none_or(|s| !used_stems.contains(s)))
        .collect()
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

/// Sends the spare copies ([`spare_keys`]) to discard. The site deletes only those at least
/// five minutes old that no row uses, and says which it kept.
fn discard(
    run: &mut Run,
    hooks: &Hooks,
    api: &SiteApi,
    site: &Site,
    db: &Database,
    own: &[String],
) -> Result<(), SiteError> {
    let send = spare_keys(run, site, db, own);
    if send.is_empty() {
        return Ok(());
    }
    let (mut deleted, mut young) = (0, 0);
    for chunk in send.chunks(MAX_CLEAN_DISCARD_KEYS) {
        let body = json!({ "keys": chunk });
        let v = call(run, hooks, &|| {
            api.post("/api/v1/media/clean/discard", Some(&body))
        })?;
        deleted += strings(&v, "deleted").len();
        young += strings(&v, "young").len();
    }
    run.line(
        key!("cli.media_clean.discard_done"),
        &[
            ("deleted", num(run.cx.text, deleted)),
            ("young", num(run.cx.text, young)),
        ],
    );
    if young > 0 {
        run.line(key!("cli.media_clean.discard_young"), &[]);
    }
    Ok(())
}

/// What a run has to do.
enum Work {
    /// Nothing to clean and nothing an earlier run left.
    Nothing,
    /// Nothing to clean, but an earlier run left old keys queued for the trash (`old`) or spare
    /// copies in R2: only the trash and discard run.
    Finish { old: usize, spare: Vec<String> },
    /// Items to clean, and the daily upload cap.
    Clean { items: Vec<Item>, cap: i64 },
}

/// Refuses unless anonymity mode is on; reads what is left and the daily upload cap. With
/// nothing left, looks for what an earlier run left (read from D1 and R2, so no token is
/// minted when there is nothing).
fn prepare(run: &mut Run, site: &Site, db: &Database) -> Result<Work, Failure> {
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
    let items = read_items(run, db)?;
    // Files and videos are never cleaned (their author or location cannot be removed): say so.
    let kept = db
        .rows(
            "SELECT COUNT(*) AS n FROM media WHERE kind <> 'picture'",
            &[],
        )
        .map_err(|e| run.api(&e))?
        .first()
        .and_then(|r| r.get("n"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if kept > 0 {
        let kept = usize::try_from(kept).unwrap_or(usize::MAX);
        run.line(key!("cli.media_clean.files_kept"), &counted(text, kept));
    }
    if items.is_empty() {
        let queued = db
            .rows("SELECT COUNT(*) AS n FROM media_trash", &[])
            .map_err(|e| run.api(&e))?
            .first()
            .and_then(|r| r.get("n"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let old = usize::try_from(queued).unwrap_or(usize::MAX);
        let spare = spare_keys(run, site, db, &[]);
        if old == 0 && spare.is_empty() {
            run.line(key!("cli.media_clean.nothing"), &[]);
            return Ok(Work::Nothing);
        }
        return Ok(Work::Finish { old, spare });
    }
    let plan = Plan::from_value_json(get(PLAN_SETTING));
    let cap = get(UPLOAD_DAILY_BYTES_SETTING)
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(plan.limits().upload_daily_bytes);
    Ok(Work::Clean { items, cap })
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
    env: &Env,
    old: usize,
    spare: Vec<String>,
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
    if env.opts.handle_ctrl_c {
        install_ctrl_c(text)?;
    }
    let p = Progress {
        sum: Summary::default(),
        d1_read: 0,
        d1_written: 0,
        committed: 0,
        measured: 0,
        spare,
        last_commit: None,
        stop: None,
    };
    let mut slot = None;
    let later = finish(run, &mut slot, env, &p)?;
    if let Some(s) = slot.take() {
        let _ = s.finish(run.out);
    }
    match later {
        Some(e) => Err(stopped(text, &e, 0, 0)),
        None => Ok(Summary::default()),
    }
}

/// One `cost=true` status call, then the estimate. Its token lives only for that call: the
/// backup that follows can take long.
fn cost_estimate(
    run: &mut Run,
    slot: &mut Option<Session>,
    env: &Env,
    items: &[Item],
    n_batches: usize,
    cap: i64,
) -> Result<i64, Failure> {
    let tables = dump::table_rows(env.db).map_err(|e| run.api(&e))?;
    let cost = {
        let s = session(slot, run, env)?;
        let api = &s.api;
        call(run, env.hooks, &|| {
            api.clean_status(true).map(|c| json!(c.rows_per_batch))
        })
    };
    if let Some(s) = slot.take() {
        let _ = s.finish(run.out);
    }
    let per_batch = cost
        .map_err(|e| stopped(run.cx.text, &e, 0, items.len()))?
        .as_i64()
        .unwrap_or(0);
    estimate(
        run,
        items,
        n_batches,
        per_batch,
        &tables,
        cap,
        &backup::folder(None),
    );
    Ok(per_batch)
}

/// `blog media clean`. Progress goes to `out`.
///
/// # Errors
/// [`Failure`] with a stable code: `media_clean.anonymity_off`, `media_clean.unconfirmed`
/// (estimate shown, no `--yes`), `media_clean.backup_mismatch`, `media_clean.stopped` (a daily
/// limit: done and left in the message, run again after the reset), or the site's error. Every
/// token the run minted is revoked on every path.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
    opts: &Options,
    hooks: &Hooks,
) -> Result<Summary, Failure> {
    let _lock = Lock::take(cx)?;
    let (st, site) = deploy::start(client, account_id, cx)?;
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
    let env = Env {
        site: &site,
        db: &db,
        opts,
        hooks,
    };
    let (items, cap) = match prepare(&mut run, &site, &db)? {
        Work::Nothing => return Ok(Summary::default()),
        Work::Finish { old, spare } => return finish_earlier(&mut run, &env, old, spare),
        Work::Clean { items, cap } => (items, cap),
    };
    (hooks.after_read)();
    if opts.handle_ctrl_c {
        install_ctrl_c(text)?;
    }
    let groups = batches(&items);
    let mut slot = None;
    let per_batch = cost_estimate(&mut run, &mut slot, &env, &items, groups.len(), cap)?;
    if !opts.yes {
        return Err(unconfirmed(text));
    }

    let dir = backup::locked(&mut run, &site, &backup::Options::default())?;
    let shown = check_manifest(&run, &dir, &items)?;
    let files: usize = items.iter().map(|i| i.files.len()).sum();
    let mut args = counted(text, files).to_vec();
    args.push(("path", shown));
    run.line(key!("cli.media_clean.backup_checked"), &args);

    let p = clean_batches(&mut run, &mut slot, &env, &items, &groups)?;
    if p.measured > 0 {
        // Next to the estimate's rows (`estimate_rows`), for the batches that were measured.
        let mut args = vec![
            ("read", num(text, usize_of(p.d1_read))),
            ("written", num(text, usize_of(p.d1_written))),
            ("measured", num(text, p.measured)),
            ("batches", num(text, p.committed)),
        ];
        let line = match usize::try_from(per_batch).unwrap_or(0) {
            0 => key!("cli.media_clean.d1_total_no_estimate"),
            n => {
                args.push(("estimate", num(text, n.saturating_mul(p.measured))));
                key!("cli.media_clean.d1_total")
            }
        };
        run.line(line, &args);
    }
    // Old files and spare copies, unless D1 or the write budget is spent for the day (those
    // calls would be refused too) or the site failed in another way.
    let later = if matches!(p.stop, None | Some(SiteError::DailyQuota)) {
        finish(&mut run, &mut slot, &env, &p)?
    } else {
        None
    };
    if let Some(s) = slot.take() {
        let _ = s.finish(run.out);
    }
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

/// D1's counts from a commit answer, or `None` when they were not measured: an older Worker
/// sends no fields, and the answer to a resend of a commit that already landed says 0 and 0
/// (a real commit always reads rows).
fn measured_rows(answer: &Value) -> Option<(u64, u64)> {
    let read = answer.get("d1_rows_read")?.as_u64()?;
    let written = answer.get("d1_rows_written")?.as_u64()?;
    (read > 0 || written > 0).then_some((read, written))
}

fn usize_of(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// What the batches came to.
struct Progress {
    sum: Summary,
    /// D1's own count over every commit of the run, from the commit answers.
    d1_read: u64,
    d1_written: u64,
    /// Commits that landed, and those among them whose answer carried D1's numbers.
    committed: usize,
    measured: usize,
    /// Staged copies no commit took, for the discard.
    spare: Vec<String>,
    last_commit: Option<i64>,
    /// The error that stopped the batches, if one did.
    stop: Option<SiteError>,
}

/// Per batch: stage each part of each item, then commit; an item the site names in a conflict
/// is dropped and the rest resent (the commit is all or nothing).
fn clean_batches(
    run: &mut Run,
    slot: &mut Option<Session>,
    env: &Env,
    items: &[Item],
    groups: &[Vec<usize>],
) -> Result<Progress, Failure> {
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
    'batches: for (n, group) in groups.iter().enumerate() {
        let s = session(slot, run, env)?;
        let mut ready: Vec<(i64, Value, Vec<String>)> = Vec::new();
        for &i in group {
            let item = &items[i];
            let id = item.id.to_string();
            match stage_item(run, hooks, &s.api, item) {
                Staged::Ready(body, keys) => ready.push((item.id, body, keys)),
                Staged::Clean(keys) => {
                    p.sum.already += 1;
                    p.spare.extend(keys);
                    run.line(key!("cli.media_clean.already_clean"), &[("id", id)]);
                }
                Staged::Gone(keys) => {
                    p.sum.skipped += 1;
                    p.spare.extend(keys);
                    run.line(key!("cli.media_clean.gone"), &[("id", id)]);
                }
                Staged::Failed(e, keys) => {
                    p.spare.extend(keys);
                    p.spare.extend(ready.into_iter().flat_map(|r| r.2));
                    p.stop = Some(e);
                    break 'batches;
                }
            }
        }
        while !ready.is_empty() {
            let body = json!({ "items": ready.iter().map(|r| r.1.clone()).collect::<Vec<_>>() });
            let api = &s.api;
            match call(run, hooks, &|| {
                api.post("/api/v1/media/clean/commit", Some(&body))
            }) {
                Ok(answer) => {
                    let rows = measured_rows(&answer);
                    p.committed += 1;
                    if let Some((read, written)) = rows {
                        p.measured += 1;
                        p.d1_read = p.d1_read.saturating_add(read);
                        p.d1_written = p.d1_written.saturating_add(written);
                    }
                    p.sum.cleaned += ready.len();
                    p.last_commit = Some((hooks.now_ms)());
                    let left = items.len() - p.sum.cleaned - p.sum.already;
                    let mut args = vec![
                        ("b", num(run.cx.text, n + 1)),
                        ("total", num(run.cx.text, groups.len())),
                        ("left", num(run.cx.text, left)),
                    ];
                    let line = if let Some((read, written)) = rows {
                        args.push(("read", num(run.cx.text, usize_of(read))));
                        args.push(("written", num(run.cx.text, usize_of(written))));
                        key!("cli.media_clean.batch_done")
                    } else {
                        key!("cli.media_clean.batch_done_unmeasured")
                    };
                    run.line(line, &args);
                    (hooks.after_commit)(&s.revoker);
                    break;
                }
                Err(SiteError::CleanConflict { media_id: Some(id) })
                    if ready.iter().any(|r| r.0 == id) =>
                {
                    let at = ready.iter().position(|r| r.0 == id).unwrap_or(0);
                    let (_, _, keys) = ready.remove(at);
                    p.spare.extend(keys);
                    p.sum.skipped += 1;
                    run.line(key!("cli.media_clean.conflict"), &[("id", id.to_string())]);
                }
                Err(e) => {
                    p.spare.extend(ready.into_iter().flat_map(|r| r.2));
                    p.stop = Some(e);
                    break 'batches;
                }
            }
        }
    }
    p.sum.left = items.len() - p.sum.cleaned - p.sum.already;
    Ok(p)
}

/// Trash until done, then one discard pass. A site error is returned to report, not raised.
fn finish(
    run: &mut Run,
    slot: &mut Option<Session>,
    env: &Env,
    p: &Progress,
) -> Result<Option<SiteError>, Failure> {
    let s = session(slot, run, env)?;
    let api = &s.api;
    let ended = trash(run, env.hooks, api, p.last_commit).and_then(|deleted| {
        let args = counted(run.cx.text, deleted);
        run.line(key!("cli.media_clean.trash_done"), &args);
        discard(run, env.hooks, api, env.site, env.db, &p.spare)
    });
    Ok(ended.err())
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
