//! The media pass of `blog backup`: plan each object, fetch in parallel batches, apply in order.

use super::{
    Downloaded, Entry, MANIFEST, MAX_OBJECT, Manifest, RowReason, RowsStop, each_media_row,
    hash_file, plain_md5, row_invalid, row_keys, safe_key, write_atomic,
};
use crate::cloudflare::{ApiError, ApiErrorKind, Call, Client, Endpoint, ObjectError};
use crate::d1::Database;
use crate::deploy::Site;
use crate::packages_backup;
use crate::setup::{Failure, Run};
use crate::state::BackupMedia;
use crate::text::Code;
use md5::Digest;
use plumblog_auth::base64url::hex;
use plumblog_i18n::key;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Counts of one media pass.
#[derive(Default)]
pub(super) struct Tally {
    pub(super) copied: u64,
    pub(super) kept: u64,
    pub(super) bytes: u64,
    pub(super) missing: u64,
    pub(super) failed: u64,
    /// The first [`MISSING_SHOWN`] missing keys, as shown.
    pub(super) missing_keys: Vec<String>,
}

/// Missing keys named one by one; a wrong path or bucket makes every object missing, and
/// thousands of lines would hide the summary.
pub(crate) const MISSING_SHOWN: usize = 20;

impl Tally {
    pub(super) fn record(&self) -> BackupMedia {
        BackupMedia {
            objects: self.copied + self.kept,
            bytes: self.bytes,
            missing: self.missing,
            failed: self.failed,
        }
    }
}

/// Prints one per-object problem as an error line; the run goes on.
pub(crate) fn problem(run: &mut Run, code: Code, key: plumblog_i18n::Key, args: &[(&str, String)]) {
    let line = run.cx.text.error_line(code, &run.t(key, args));
    let _ = writeln!(run.out, "{line}");
}

struct Media<'a, 'b> {
    run: &'a mut Run<'b>,
    site: &'a Site,
    dir: PathBuf,
    manifest: Manifest,
    tally: Tally,
    seen: HashSet<String>,
    /// Planned items not yet fetched and applied, in order.
    pending: Vec<Plan>,
    /// Sum of the sizes of the pending GETs: they are held in memory together.
    pending_bytes: u64,
}

/// GETs in flight at once; R2's REST API answers each in about a second.
const PARALLEL: usize = 6;
/// A batch is applied when it holds this many GETs or bytes, so memory stays bounded.
const BATCH_OBJECTS: usize = 24;
const BATCH_BYTES: u64 = 128 * 1024 * 1024;

/// What one object (or bad row) needs; decided without a request, applied in order.
enum Plan {
    /// Already planned in this run.
    Skip,
    Unsafe(String),
    Kept(u64),
    TooBig(String),
    Invalid(serde_json::Map<String, Value>, RowReason),
    Fetch {
        key: String,
        want: u64,
        shown: String,
    },
}

/// Boxed: the hash states make a [`Downloaded`] large.
type Got = Result<Option<(Box<Downloaded>, Option<String>)>, ObjectError>;

/// The outcome of a [`Plan::Fetch`]'s GET.
enum Fetched {
    Got(Got),
    /// No GET was started, because an earlier one stopped the run.
    NotStarted,
}

/// One GET straight into a temp file beside `path`, hashed as it arrives.
fn fetch(client: &Client, call: &Call, limit: u64, path: &Path) -> Got {
    let got = client.get_object_into(call, limit, &|| Downloaded::create(path).map(Box::new))?;
    Ok(got)
}

impl Media<'_, '_> {
    fn save_manifest(&self) -> Result<(), Failure> {
        let path = self.dir.join(MANIFEST);
        let text = serde_json::to_string_pretty(&self.manifest).unwrap_or_default();
        write_atomic(&path, text.as_bytes()).map_err(|e| self.unwritable(&path, &e))
    }

    fn unwritable(&self, path: &Path, e: &std::io::Error) -> Failure {
        Failure::new(
            Code::BackupMediaUnwritable,
            self.run.cx.text,
            key!("cli.error.backup_media_unwritable"),
            &[
                ("path", path.display().to_string()),
                ("reason", e.to_string()),
            ],
        )
    }

    /// Whether `key`'s file is already here, with the size D1 gives and the recorded hash.
    fn verified(&self, key: &str, want: u64, path: &Path) -> bool {
        let Some(e) = self.manifest.objects.get(key) else {
            return false;
        };
        e.bytes == want && hash_file(path).is_ok_and(|(len, sha)| len == want && sha == e.sha256)
    }

    /// Decides what one object needs, with no request: the checks that need none.
    fn plan(&mut self, key: &str, want: u64) -> Plan {
        if !self.seen.insert(key.to_string()) {
            return Plan::Skip;
        }
        let shown = key.chars().filter(|c| !c.is_control()).collect::<String>();
        if !safe_key(key) {
            return Plan::Unsafe(shown);
        }
        if self.verified(key, want, &self.dir.join(key)) {
            return Plan::Kept(want);
        }
        if want > MAX_OBJECT {
            return Plan::TooBig(shown);
        }
        Plan::Fetch {
            key: key.to_string(),
            want,
            shown,
        }
    }

    /// Applies one planned object, in order. `fetched` is the GET's outcome for a
    /// [`Plan::Fetch`]. `Err` only for what stops the run (a bad token, a full disk).
    fn apply(&mut self, plan: Plan, fetched: Fetched) -> Result<(), Failure> {
        let (key, want, shown) = match plan {
            Plan::Skip => return Ok(()),
            Plan::Unsafe(shown) => {
                self.tally.failed += 1;
                problem(
                    self.run,
                    Code::BackupKeyUnsafe,
                    key!("cli.error.backup_key_unsafe"),
                    &[("key", shown)],
                );
                return Ok(());
            }
            Plan::Kept(want) => {
                self.tally.kept += 1;
                self.tally.bytes += want;
                return Ok(());
            }
            Plan::TooBig(shown) => {
                self.tally.failed += 1;
                problem(
                    self.run,
                    Code::BackupObjectTooBig,
                    key!("cli.error.backup_object_too_big"),
                    &[("key", shown), ("limit", MAX_OBJECT.to_string())],
                );
                return Ok(());
            }
            Plan::Invalid(row, reason) => {
                self.tally.failed += 1;
                row_invalid(
                    self.run,
                    &row,
                    &reason,
                    Code::BackupRowInvalid,
                    key!("cli.error.backup_row_invalid"),
                );
                return Ok(());
            }
            Plan::Fetch { key, want, shown } => (key, want, shown),
        };
        let path = self.dir.join(&key);
        let object = match fetched {
            Fetched::Got(Ok(Some(o))) => o,
            Fetched::Got(Ok(None)) => {
                self.tally.missing += 1;
                if self.tally.missing_keys.len() < MISSING_SHOWN {
                    self.tally.missing_keys.push(shown.clone());
                    problem(
                        self.run,
                        Code::BackupObjectMissing,
                        key!("cli.error.backup_object_missing"),
                        &[("key", shown)],
                    );
                }
                return Ok(());
            }
            Fetched::Got(Err(ObjectError::Api(e))) => return self.read_failed(&e, shown),
            Fetched::Got(Err(ObjectError::Sink(e))) => return Err(self.unwritable(&path, &e)),
            // Every taken index gets its GET, so this only follows a run-stopping error
            // earlier in order, which `apply` returned first.
            Fetched::NotStarted => return Ok(()),
        };
        let (object, etag) = object;
        let got = object.len;
        if got != want {
            self.tally.failed += 1;
            problem(
                self.run,
                Code::BackupSizeMismatch,
                key!("cli.error.backup_size_mismatch"),
                &[
                    ("key", shown),
                    ("got", got.to_string()),
                    ("want", want.to_string()),
                ],
            );
            return Ok(());
        }
        if let Some(etag) = etag.as_deref().and_then(plain_md5)
            && !etag.eq_ignore_ascii_case(&hex(&object.md5.clone().finalize()))
        {
            self.tally.failed += 1;
            problem(
                self.run,
                Code::BackupChecksumMismatch,
                key!("cli.error.backup_checksum_mismatch"),
                &[("key", shown), ("etag", etag.to_string())],
            );
            return Ok(());
        }
        let sha256 = hex(&object.sha.clone().finalize());
        object
            .persist(&path)
            .map_err(|e| self.unwritable(&path, &e))?;
        self.manifest
            .objects
            .insert(key, Entry { bytes: got, sha256 });
        self.save_manifest()?;
        self.tally.copied += 1;
        self.tally.bytes += got;
        Ok(())
    }

    /// A failed read stops the run when the token is the problem (every later object would
    /// fail the same way); otherwise it counts against this object and the run goes on.
    fn read_failed(&mut self, e: &ApiError, key: String) -> Result<(), Failure> {
        if stops_run(e) {
            return Err(self.run.api(e));
        }
        self.tally.failed += 1;
        let reason = self.run.api(e).message;
        problem(
            self.run,
            Code::BackupObjectFailed,
            key!("cli.error.backup_object_failed"),
            &[("key", key), ("reason", reason)],
        );
        Ok(())
    }

    /// Fetches the batch's objects up to [`PARALLEL`] at a time, then applies every item in
    /// order from this thread (files, manifest, tallies, output), so the result is what a
    /// serial run gives. A token error stops new GETs at once; items after it are dropped.
    fn flush(&mut self) -> Result<(), Failure> {
        let items = std::mem::take(&mut self.pending);
        self.pending_bytes = 0;
        // One byte over D1's size is enough to see a mismatch, and bounds what a wrong row
        // can make the batch hold.
        let jobs: Vec<(&str, u64)> = items
            .iter()
            .filter_map(|p| match p {
                Plan::Fetch { key, want, .. } => Some((key.as_str(), (*want + 1).min(MAX_OBJECT))),
                _ => None,
            })
            .collect();
        let slots: Vec<Mutex<Option<Got>>> = jobs.iter().map(|_| Mutex::new(None)).collect();
        let client: &Client = self.run.client;
        let bucket = &self.site.bucket;
        let dir = &self.dir;
        let next = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for _ in 0..PARALLEL.min(jobs.len()) {
                scope.spawn(|| {
                    loop {
                        // Checked before taking an index: an index taken is always fetched,
                        // so nothing before a failing item is skipped.
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        let n = next.fetch_add(1, Ordering::SeqCst);
                        let Some((key, limit)) = jobs.get(n) else {
                            return;
                        };
                        let call = Call::new(Endpoint::R2ObjectGet)
                            .param("bucket_name", bucket.clone())
                            .param("object_key", *key);
                        let got = fetch(client, &call, *limit, &dir.join(key));
                        if matches!(&got, Err(ObjectError::Api(e)) if stops_run(e)) {
                            stop.store(true, Ordering::SeqCst);
                        }
                        if let Ok(mut slot) = slots[n].lock() {
                            *slot = Some(got);
                        }
                    }
                });
            }
        });
        let mut results = slots
            .into_iter()
            .map(|m| m.into_inner().ok().flatten())
            .collect::<Vec<_>>()
            .into_iter();
        for plan in items {
            let fetched = if matches!(plan, Plan::Fetch { .. }) {
                results
                    .next()
                    .flatten()
                    .map_or(Fetched::NotStarted, Fetched::Got)
            } else {
                Fetched::NotStarted
            };
            self.apply(plan, fetched)?;
        }
        Ok(())
    }

    fn queue(&mut self, plan: Plan) -> Result<(), Failure> {
        if let Plan::Fetch { want, .. } = &plan {
            self.pending_bytes += want;
        }
        self.pending.push(plan);
        let gets = self
            .pending
            .iter()
            .filter(|p| matches!(p, Plan::Fetch { .. }))
            .count();
        if self.pending_bytes >= BATCH_BYTES || gets >= BATCH_OBJECTS {
            self.flush()?;
        }
        Ok(())
    }

    /// Every media row's objects.
    fn all(&mut self, db: &Database) -> Result<(), Failure> {
        let rows = each_media_row(db, "id, r2_key, bytes, variants_json", |row| {
            match row_keys(row) {
                Ok(keys) => {
                    for k in keys {
                        let plan = self.plan(&k.key, k.bytes);
                        self.queue(plan)?;
                    }
                }
                Err(reason) => self.queue(Plan::Invalid(row.clone(), reason))?,
            }
            Ok(())
        });
        match rows {
            Ok(()) => self.flush(),
            Err(RowsStop::Stopped(f)) => Err(f),
            Err(RowsStop::Db(e)) => {
                // What was read before the failure still counts, as it does serially.
                self.flush()?;
                Err(self.run.api(&e))
            }
        }
    }
}

/// A token problem: every later object would fail the same way, so the run stops.
pub(crate) fn stops_run(e: &ApiError) -> bool {
    matches!(
        e.kind,
        ApiErrorKind::InvalidToken | ApiErrorKind::MissingPermission(_) | ApiErrorKind::BaseRefused
    )
}

/// Copies every media file into `<dir>/media/`, then `packages/`. The tally is returned with
/// the error that stopped the run, if any, so the record still says how far it got.
pub(super) fn media(
    run: &mut Run,
    site: &Site,
    db: &Database,
    dir: &str,
) -> (Tally, Option<Failure>) {
    let root = run.cx.dir.join(dir).join("media");
    run.line(key!("cli.backup.media_start"), &[("dir", dir.to_string())]);
    let manifest = match fs::read_to_string(root.join(MANIFEST)) {
        Ok(t) => serde_json::from_str(&t).unwrap_or_else(|e| {
            run.line(
                key!("cli.backup.manifest_reset"),
                &[
                    ("path", root.join(MANIFEST).display().to_string()),
                    ("reason", e.to_string()),
                ],
            );
            Manifest::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Manifest::default(),
        Err(e) => {
            run.line(
                key!("cli.backup.manifest_reset"),
                &[
                    ("path", root.join(MANIFEST).display().to_string()),
                    ("reason", e.to_string()),
                ],
            );
            Manifest::default()
        }
    };
    let mut m = Media {
        run,
        site,
        dir: root,
        manifest,
        tally: Tally::default(),
        seen: HashSet::new(),
        pending: Vec::new(),
        pending_bytes: 0,
    };
    let stopped = packages_backup::after(m.all(db).err(), m.run, site, db, dir);
    (m.tally, stopped)
}
