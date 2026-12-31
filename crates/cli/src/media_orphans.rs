//! `blog media clean --orphans` (#497): files under `media/` in R2 that nothing in the database
//! names, such as the one a rare failed upload leaves (docs/decisions/2026-12-08-orphan-sweep.md).
//! Without `--yes` it only lists them; with it each is copied under `backups/` and then deleted,
//! because no backup holds a file no row names, and "nothing names it" is only as true as the
//! database read (restored from an older backup, newer uploads look the same).

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use plumblog_i18n::key;
use serde_json::Value;

use crate::backup::{self, RowsStop};
use crate::cloudflare::{Call, Client, Endpoint, ObjectError};
use crate::d1::Database;
use crate::deploy::Site;
use crate::lock::Lock;
use crate::setup::{Context, Failure, Run, printable};
use crate::text::Code;
use crate::{admin, deploy};

/// The only keys this may touch: where uploads and their sizes live. Everything else in the
/// bucket (cleaned copies, site icons, saved pages, plugin markers, stats salts, installed
/// packages) has its own owner and is never listed or deleted.
const PREFIX: &str = "media/";
/// An object is stored a moment before its row is written; a day is far past that.
const MIN_AGE_MS: i64 = 24 * 60 * 60 * 1000;
const PAGE: usize = 100;
/// Strays deleted per fresh read of every name. A read costs a row for each item, upload and
/// queued file, so one per file would spend a large library's D1 reads for the day.
const BATCH: usize = 100;

struct Stray {
    key: String,
    bytes: u64,
    /// `YYYY-MM-DD`.
    date: String,
}

/// What became of one stray.
enum Outcome {
    Deleted,
    Gone,
    Rewritten,
    NoDate,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub found: usize,
    pub deleted: usize,
}

/// Lists the stray files and, with `yes`, saves and deletes them. Progress goes to `out`.
///
/// # Errors
/// [`Failure`] with a stable code: `media_clean.unconfirmed` (listed, no `--yes`),
/// `media_clean.row_invalid` (a row's files cannot be read, so nothing is judged stray),
/// `media_clean.stopped` (some could not be saved or deleted), or Cloudflare's error.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
    yes: bool,
) -> Result<Summary, Failure> {
    let _lock = Lock::take(cx)?;
    let (state, site) = deploy::open(client, account_id, cx, out)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state,
        secrets: Vec::new(),
    };
    let db = Database::new(client, site.db_id.clone());
    admin::check_ours(&run, &site.worker, &db)?;
    // R2 first, then the rows: whatever was uploaded while listing has its row by the read.
    let (strays, young) = list(&run, &site)?;
    let named = named(&run, &db)?;
    let strays: Vec<Stray> = strays
        .into_iter()
        .filter(|s| !named.contains(&s.key))
        .collect();
    let young = young.iter().filter(|k| !named.contains(*k)).count();
    let text = cx.text;
    if young > 0 {
        run.line(key!("cli.media_orphans.young"), &counted(&run, young));
    }
    if strays.is_empty() {
        run.line(key!("cli.media_orphans.none"), &[]);
        return Ok(Summary::default());
    }
    let mut args = counted(&run, strays.len()).to_vec();
    args.push(("size", text.bytes(strays.iter().map(|s| s.bytes).sum())));
    run.line(key!("cli.media_orphans.found"), &args);
    for s in &strays {
        run.line(
            key!("cli.media_orphans.item"),
            &[
                ("key", printable(&s.key)),
                ("size", text.bytes(s.bytes)),
                ("date", printable(&s.date)),
            ],
        );
    }
    run.line(key!("cli.media_orphans.restored"), &[]);
    if !yes {
        return Err(Failure::new(
            Code::MediaCleanUnconfirmed,
            text,
            key!("cli.error.media_orphans_unconfirmed"),
            &[],
        ));
    }
    sweep(&mut run, &site, &db, &strays)
}

fn counted(run: &Run, n: usize) -> [(&'static str, String); 2] {
    let shown = run.cx.text.number(u64::try_from(n).unwrap_or(u64::MAX));
    [("count", n.to_string()), ("n", shown)]
}

/// Every object under [`PREFIX`] at least a day old, and the keys of the younger ones. An
/// object whose age R2 does not say counts as young: never delete on a guess.
fn list(run: &Run, site: &Site) -> Result<(Vec<Stray>, Vec<String>), Failure> {
    let (mut old, mut young) = (Vec::new(), Vec::new());
    for o in &objects(run, site, PREFIX)? {
        // R2 was asked for this prefix; a reply holding anything else is still not ours.
        let Some(key) = o
            .get("key")
            .and_then(Value::as_str)
            .filter(|k| k.starts_with(PREFIX))
        else {
            continue;
        };
        match aged(run, o) {
            Some((bytes, date)) => old.push(Stray {
                key: key.to_string(),
                bytes,
                date,
            }),
            None => young.push(key.to_string()),
        }
    }
    Ok((old, young))
}

fn objects(run: &Run, site: &Site, prefix: &str) -> Result<Vec<Value>, Failure> {
    let call = Call::new(Endpoint::R2ObjectList)
        .param("bucket_name", site.bucket.clone())
        .query("prefix", prefix);
    run.client
        .call_all(&call, 1000, None)
        .map_err(|e| run.api(&e))
}

/// Size and date (`YYYY-MM-DD`) of a listed object that is old enough; `None` for a younger
/// one, and for one whose age or size R2 does not say.
fn aged(run: &Run, object: &Value) -> Option<(u64, String)> {
    // ISO 8601 UTC times of one shape compare as text, to the second.
    let cutoff = deploy::utc(run.cx.now_ms - MIN_AGE_MS).0;
    let at = object.get("last_modified")?.as_str()?.get(..19)?;
    let bytes = object.get("size")?.as_u64()?;
    (at < cutoff.get(..19)?).then(|| (bytes, at.chars().take(10).collect()))
}

/// Every key the database names: library items and their sizes, uploads in parts (open or
/// done) and the old files a clean still has queued. A row that cannot be read stops the run,
/// as its files would look stray.
fn named(run: &Run, db: &Database) -> Result<BTreeSet<String>, Failure> {
    let mut keys = BTreeSet::new();
    // The queue before and after the items: a clean moves a key between the two in one step.
    column(run, db, "media_trash", "key", &mut keys)?;
    let items = backup::each_media_row(db, "id, r2_key, bytes, variants_json", |row| {
        let found = backup::row_keys(row).map_err(|reason| {
            Failure::new(
                Code::MediaCleanRowInvalid,
                run.cx.text,
                key!("cli.error.media_clean_row_invalid"),
                &[
                    (
                        "id",
                        row.get("id").map(Value::to_string).unwrap_or_default(),
                    ),
                    ("reason", reason.render(run.cx.text)),
                ],
            )
        })?;
        keys.extend(found.into_iter().map(|k| k.key));
        Ok(())
    });
    items.map_err(|stop| match stop {
        RowsStop::Db(e) => run.api(&e),
        RowsStop::Stopped(f) => f,
    })?;
    column(run, db, "media_uploads", "r2_key", &mut keys)?;
    column(run, db, "media_trash", "key", &mut keys)?;
    Ok(keys)
}

/// Every value of the unique text column `name` of `table`, a page at a time after the last
/// one read, so a row deleted meanwhile cannot make a page skip another.
fn column(
    run: &Run,
    db: &Database,
    table: &str,
    name: &str,
    into: &mut BTreeSet<String>,
) -> Result<(), Failure> {
    let mut after = String::new();
    loop {
        let sql = format!(
            "SELECT {name} AS k FROM {table} WHERE {name} > ?1 ORDER BY {name} LIMIT {PAGE}"
        );
        let rows = db.rows(&sql, &[after.as_str()]).map_err(|e| run.api(&e))?;
        let found: Vec<&str> = rows
            .iter()
            .filter_map(|r| r.get("k").and_then(Value::as_str))
            .collect();
        into.extend(found.iter().map(|k| (*k).to_string()));
        match found.last() {
            Some(last) if rows.len() == PAGE => after = (*last).to_string(),
            _ => return Ok(()),
        }
    }
}

/// Copies each stray into `backups/orphans-<time>/`, then deletes it; one that cannot be
/// copied whole is left in R2.
fn sweep(run: &mut Run, site: &Site, db: &Database, strays: &[Stray]) -> Result<Summary, Failure> {
    let stamp = deploy::utc(run.cx.now_ms).1;
    let shown = format!("{}/orphans-{stamp}", backup::folder(None));
    let dir = run.cx.dir.join(&shown);
    run.line(key!("cli.media_orphans.copying"), &[("dir", shown.clone())]);
    let mut deleted = 0;
    let mut kept = 0;
    let mut stopped = None;
    for batch in strays.chunks(BATCH) {
        // The list is old by now: an upload or a restore may have named some of these.
        let names = match named(run, db) {
            Ok(names) => names,
            Err(f) => {
                stopped = Some(f);
                break;
            }
        };
        for s in batch {
            let (line, why) = if names.contains(&s.key) {
                (key!("cli.media_orphans.in_use"), String::new())
            } else {
                match remove(run, site, &dir, s) {
                    Ok(Outcome::Deleted) => {
                        deleted += 1;
                        continue;
                    }
                    Ok(Outcome::Gone) => (key!("cli.media_orphans.gone"), String::new()),
                    Ok(Outcome::Rewritten) => (key!("cli.media_orphans.rewritten"), String::new()),
                    Ok(Outcome::NoDate) => (key!("cli.media_orphans.no_date"), String::new()),
                    Err(why) => {
                        kept += 1;
                        (key!("cli.media_orphans.kept"), why)
                    }
                }
            };
            run.line(line, &[("key", printable(&s.key)), ("error", why)]);
        }
    }
    let mut args = counted(run, deleted).to_vec();
    args.push(("dir", shown));
    run.line(key!("cli.media_orphans.done"), &args);
    if let Some(f) = stopped {
        return Err(f);
    }
    if kept > 0 {
        return Err(Failure::new(
            Code::MediaCleanStopped,
            run.cx.text,
            key!("cli.error.media_orphans_kept"),
            &counted(run, kept),
        ));
    }
    Ok(Summary {
        found: strays.len(),
        deleted,
    })
}

fn remove(run: &Run, site: &Site, dir: &Path, s: &Stray) -> Result<Outcome, String> {
    let text = run.cx.text;
    if !backup::safe_key(&s.key) {
        return Err(text.t(key!("cli.media_orphans.bad_name"), &[]));
    }
    let object = |e: Endpoint| {
        Call::new(e)
            .param("bucket_name", site.bucket.clone())
            .param("object_key", s.key.clone())
    };
    let path = dir.join(&s.key);
    let disk = |e: std::io::Error| e.to_string();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(disk)?;
    }
    let got = run
        .client
        .get_object_into(&object(Endpoint::R2ObjectGet), backup::MAX_OBJECT, &|| {
            fs::File::create(&path)
        })
        .map_err(|e| match e {
            ObjectError::Api(e) => e.message(text),
            ObjectError::Sink(e) => e.to_string(),
        })?;
    let Some((file, _)) = got else {
        return Ok(Outcome::Gone);
    };
    file.sync_all().map_err(disk)?;
    if fs::metadata(&path).map_err(disk)?.len() != s.bytes {
        return Err(text.t(key!("cli.media_orphans.short_copy"), &[]));
    }
    // A size's key is the hash of its bytes: a retried upload writes this very object again,
    // before its row. So R2's date is asked last, one request before the delete.
    let now = objects(run, site, &s.key).map_err(|f| f.message)?;
    let this = |o: &&Value| o.get("key").and_then(Value::as_str) == Some(s.key.as_str());
    match now.iter().find(this) {
        None => return Ok(Outcome::Gone),
        Some(o)
            if o.get("last_modified")
                .and_then(Value::as_str)
                .and_then(|m| m.get(..19))
                .is_none() =>
        {
            return Ok(Outcome::NoDate);
        }
        Some(o) if aged(run, o).is_none() => return Ok(Outcome::Rewritten),
        Some(_) => {}
    }
    run.client
        .call(&object(Endpoint::R2ObjectDelete))
        .map(|_| Outcome::Deleted)
        .map_err(|e| e.message(text))
}
