//! `blog restore --media`: the media files `blog backup` saved in `<dir>/media/` put back into
//! R2. The current database decides what is restored (every original and variant its `media`
//! rows name), so restore the database first. Each local file must match both the backup's
//! manifest (size, SHA-256) and the size D1 records; without `--yes` that check is all that
//! runs. With it, an object R2 lacks is uploaded and read back; one R2 has with the same bytes
//! is kept, and one with other bytes is never overwritten (a conflict the owner decides). So a
//! re-run resumes and a finished run writes nothing, with no state of its own. The backup
//! folder is only read. Installed packages' objects follow (`crate::packages_backup`).

use crate::backup::{
    HashSink, MANIFEST, MAX_OBJECT, MISSING_SHOWN, Manifest, ObjectKey, RowsStop, each_media_row,
    folder, hash_file, problem, row_invalid, row_keys, safe_key, stops_run,
};
use crate::cloudflare::s3::{self, Keys, PartsError, Step};
use crate::cloudflare::{ApiError, ApiErrorKind, Call, Endpoint, ObjectError, Permission};
use crate::d1::Database;
use crate::deploy::{Lock, Site, open};
use crate::migrations;
use crate::setup::{self, Context, Failure, Run};
use crate::text::Code;
use plumblog_auth::base64url::hex;
use plumblog_i18n::key;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// What the owner asked for.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Backup folder, relative to the site folder or absolute (default `backups`).
    pub from: Option<PathBuf>,
    /// Without it only the local check and the plan run; R2 is not called.
    pub yes: bool,
}

/// Hash digits shown in a conflict: enough to tell two files apart at a glance.
const SHORT: usize = 12;

fn short(sha: &str) -> String {
    sha.chars().take(SHORT).collect()
}

#[derive(Default)]
struct Tally {
    /// Verified locally; the plan's count.
    ready: u64,
    ready_bytes: u64,
    put: u64,
    put_bytes: u64,
    kept: u64,
    missing: u64,
    conflict: u64,
    /// Every failure, `retry` included.
    failed: u64,
    /// Failed on a Cloudflare error: the only failures a plain re-run can fix.
    retry: u64,
    missing_keys: Vec<String>,
}

struct Media<'a, 'b> {
    run: &'a mut Run<'b>,
    site: &'a Site,
    root: PathBuf,
    manifest: Manifest,
    yes: bool,
    tally: Tally,
    /// Each key handled, with the size and type its first row gives.
    seen: HashMap<String, (u64, Option<String>)>,
    /// `r2_key` of rows whose keys cannot be read: their files are not "unlisted".
    unreadable: HashSet<String>,
    unreadable_rows: u64,
    /// S3 credentials, read once the first object too big for one REST PUT needs them.
    s3_keys: Option<Keys>,
}

impl Media<'_, '_> {
    fn failed(&mut self, code: Code, k: plumblog_i18n::Key, args: &[(&str, String)]) {
        self.tally.failed += 1;
        problem(self.run, code, k, args);
    }

    fn corrupt(&mut self, shown: String, reason: String) {
        self.failed(
            Code::RestoreMediaCorrupt,
            key!("cli.error.restore_media_corrupt"),
            &[("key", shown), ("reason", reason)],
        );
    }

    /// The backup's copy of `key`, only if it matches the manifest and the size D1 records;
    /// otherwise counted (missing or failed) and `None`.
    fn local(&mut self, key: &str, want: u64, shown: &str) -> Option<(PathBuf, String)> {
        let path = self.root.join(key);
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.tally.missing += 1;
                if self.tally.missing_keys.len() < MISSING_SHOWN {
                    self.tally.missing_keys.push(shown.to_string());
                    problem(
                        self.run,
                        Code::RestoreMediaMissing,
                        key!("cli.error.restore_media_missing"),
                        &[("key", shown.to_string())],
                    );
                }
                return None;
            }
            Err(e) => {
                let reason = self.run.t(
                    key!("cli.restore.corrupt_unreadable"),
                    &[("reason", e.to_string())],
                );
                self.corrupt(shown.to_string(), reason);
                return None;
            }
        };
        let Some(entry) = self.manifest.objects.get(key).cloned() else {
            let reason = self.run.t(key!("cli.restore.corrupt_unrecorded"), &[]);
            self.corrupt(shown.to_string(), reason);
            return None;
        };
        if want > MAX_OBJECT {
            self.failed(
                Code::RestoreMediaTooBig,
                key!("cli.error.restore_media_too_big"),
                &[
                    ("key", shown.to_string()),
                    ("limit", MAX_OBJECT.to_string()),
                ],
            );
            return None;
        }
        // Checked before reading, so a wrong file is never read through.
        if meta.len() != want {
            let reason = self.run.t(
                key!("cli.restore.corrupt_database"),
                &[("got", meta.len().to_string()), ("want", want.to_string())],
            );
            self.corrupt(shown.to_string(), reason);
            return None;
        }
        let (len, sha) = match hash_file(&path) {
            Ok(h) => h,
            Err(e) => {
                let reason = self.run.t(
                    key!("cli.restore.corrupt_unreadable"),
                    &[("reason", e.to_string())],
                );
                self.corrupt(shown.to_string(), reason);
                return None;
            }
        };
        if len != entry.bytes || sha != entry.sha256 {
            let reason = self.run.t(
                key!("cli.restore.corrupt_manifest"),
                &[
                    ("got", len.to_string()),
                    ("sha", short(&sha)),
                    ("want", entry.bytes.to_string()),
                    ("want_sha", short(&entry.sha256)),
                ],
            );
            self.corrupt(shown.to_string(), reason);
            return None;
        }
        Some((path, sha))
    }

    fn call(&self, endpoint: Endpoint, key: &str) -> Call {
        Call::new(endpoint)
            .param("bucket_name", self.site.bucket.clone())
            .param("object_key", key)
    }

    /// The SHA-256 and size of R2's object under `key`, `None` if it has none.
    fn remote(&self, key: &str) -> Result<Option<(String, u64)>, ApiError> {
        let got = self
            .run
            .client
            .get_object_into(&self.call(Endpoint::R2ObjectGet, key), MAX_OBJECT, &|| {
                Ok(HashSink::default())
            })
            .map_err(ObjectError::api)?;
        Ok(got.map(|(h, _)| (hex(&h.sha.finalize()), h.len)))
    }

    /// A token problem stops the run; anything else counts against this object.
    fn api_failed(&mut self, e: &ApiError, shown: String) -> Result<(), Failure> {
        if stops_run(e) {
            return Err(self.run.api(e));
        }
        let reason = self.run.api(e).message;
        self.tally.retry += 1;
        self.failed(
            Code::RestoreMediaFailed,
            key!("cli.error.restore_media_failed"),
            &[("key", shown), ("reason", reason)],
        );
        Ok(())
    }

    /// One object. `Err` only for what stops the run (a bad token).
    /// One line per object put back (`Some(bytes)`) or found identical, so a long run shows how
    /// far it got, and a killed one where it stopped.
    fn progress(&mut self, shown: String, put: Option<u64>) {
        match put {
            Some(bytes) => self.run.line(
                key!("cli.restore.media_object_put"),
                &[("key", shown), ("bytes", bytes.to_string())],
            ),
            None => self
                .run
                .line(key!("cli.restore.media_object_kept"), &[("key", shown)]),
        }
    }

    fn object(&mut self, k: ObjectKey) -> Result<(), Failure> {
        let shown = k
            .key
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>();
        if let Some((bytes, mime)) = self.seen.get(&k.key) {
            // The same object named twice is handled once; two rows that disagree on it
            // cannot both be right, so that is reported, not skipped.
            if *bytes != k.bytes || *mime != k.mime {
                let (bytes, mime) = (bytes.to_string(), mime.clone().unwrap_or_default());
                self.failed(
                    Code::RestoreMediaFailed,
                    key!("cli.error.restore_media_rows_disagree"),
                    &[
                        ("key", shown),
                        ("bytes", bytes),
                        ("mime", mime),
                        ("other_bytes", k.bytes.to_string()),
                        ("other_mime", k.mime.unwrap_or_default()),
                    ],
                );
            }
            return Ok(());
        }
        self.seen.insert(k.key.clone(), (k.bytes, k.mime.clone()));
        if !safe_key(&k.key) {
            self.failed(
                Code::RestoreMediaKeyUnsafe,
                key!("cli.error.restore_media_key_unsafe"),
                &[("key", shown)],
            );
            return Ok(());
        }
        let Some(mime) = k.mime.filter(|m| !m.is_empty()) else {
            self.failed(
                Code::RestoreMediaFailed,
                key!("cli.error.restore_media_no_mime"),
                &[("key", shown)],
            );
            return Ok(());
        };
        let Some((path, sha)) = self.local(&k.key, k.bytes, &shown) else {
            return Ok(());
        };
        let size = k.bytes;
        if !self.yes {
            self.tally.ready += 1;
            self.tally.ready_bytes += size;
            return Ok(());
        }
        match self.remote(&k.key) {
            Ok(None) => {}
            Ok(Some((theirs, _))) if theirs == sha => {
                self.tally.kept += 1;
                self.progress(shown, None);
                return Ok(());
            }
            Ok(Some((theirs, their_size))) => {
                self.tally.conflict += 1;
                problem(
                    self.run,
                    Code::RestoreMediaConflict,
                    key!("cli.error.restore_media_conflict"),
                    &[
                        ("key", shown),
                        ("r2_bytes", their_size.to_string()),
                        ("r2_sha", short(&theirs)),
                        ("bytes", size.to_string()),
                        ("sha", short(&sha)),
                    ],
                );
                return Ok(());
            }
            Err(e) => return self.api_failed(&e, shown),
        }
        // R2 replaces an object that appears between this read and the write. Wrangler
        // 4.160.0 `putRemoteObject` sends no conditional header (only `putHeaderKeys`:
        // cache-control ... expires), so none is relied on here. The gap is accepted: the
        // Worker names an original `media/<128 random bits>/<name>` and a variant after the
        // original plus the variant's SHA-256 (`crates/worker/src/api/v1/media.rs`), so no
        // other writer picks the same key, and the deploy lock keeps a second run out.
        if !self.put(&k.key, &shown, mime, path, size)? {
            return Ok(());
        }
        let detail = match self.remote(&k.key) {
            Ok(Some((theirs, _))) if theirs == sha => {
                self.tally.put += 1;
                self.tally.put_bytes += size;
                self.progress(shown, Some(size));
                return Ok(());
            }
            Ok(Some((theirs, their_size))) => self.run.t(
                key!("cli.restore.readback_other"),
                &[("bytes", their_size.to_string()), ("sha", short(&theirs))],
            ),
            Ok(None) => self.run.t(key!("cli.restore.readback_absent"), &[]),
            Err(e) => return self.api_failed(&e, shown),
        };
        self.failed(
            Code::RestoreMediaFailed,
            key!("cli.error.restore_media_verify_failed"),
            &[("key", shown), ("detail", detail)],
        );
        Ok(())
    }

    /// One REST PUT, or in parts over the REST limit (300 MiB, measured). `Ok(false)` when it
    /// failed (counted and reported).
    fn put(
        &mut self,
        key: &str,
        shown: &str,
        mime: String,
        path: PathBuf,
        size: u64,
    ) -> Result<bool, Failure> {
        if size > self.run.client.r2_parts().0 {
            return self.in_parts(key, shown, &mime, &path, size);
        }
        let put = self.call(Endpoint::R2ObjectPut, key).raw_file(mime, path);
        match self.run.client.put_object(&put) {
            Ok(()) => Ok(true),
            Err(e) => self.api_failed(&e, shown.to_string()).map(|()| false),
        }
    }

    /// An object over the REST PUT limit, sent in parts through R2's S3 API. `Ok(false)`
    /// when it failed (counted and reported); `Err` only for what stops the run.
    fn in_parts(
        &mut self,
        key: &str,
        shown: &str,
        mime: &str,
        path: &Path,
        size: u64,
    ) -> Result<bool, Failure> {
        let client = self.run.client;
        if self.s3_keys.is_none() {
            match s3::keys(client) {
                Ok(k) => self.s3_keys = Some(k),
                Err(e) if stops_run(&e) => return Err(self.run.api(&e)),
                Err(e) => {
                    let message = self.run.api(&e).message;
                    let reason = self.run.t(
                        key!("cli.restore.parts_no_token_id"),
                        &[("detail", message)],
                    );
                    let err = PartsError {
                        step: Step::Keys,
                        status: e.status,
                        detail: e.to_string(),
                        // Only a verify reply with no usable token id is a refusal here (401/403
                        // stop the run above); a 5xx, 429 or lost connection is a re-run's job.
                        denied: e.kind == ApiErrorKind::Malformed
                            && e.status.is_none()
                            && e.errors.is_empty(),
                        abort_failed: None,
                    };
                    self.parts_failed(&err, shown, size, reason);
                    return Ok(false);
                }
            }
        }
        let Some(keys) = self.s3_keys.as_ref() else {
            return Ok(false);
        };
        let run = &mut *self.run;
        let shown_part = shown.to_string();
        let mut on_part = |number: u64, count: u64| {
            run.line(
                key!("cli.restore.media_part_put"),
                &[
                    ("key", shown_part.clone()),
                    ("number", number.to_string()),
                    ("count", count.to_string()),
                ],
            );
        };
        let outcome = s3::put_in_parts(
            client,
            keys,
            &self.site.bucket,
            key,
            mime,
            path,
            size,
            &mut on_part,
        );
        match outcome {
            Ok(()) => Ok(true),
            Err(e) => {
                let reason = e.detail.clone();
                self.parts_failed(&e, shown, size, reason);
                Ok(false)
            }
        }
    }

    /// Reports a failed upload in parts: refused credentials say what token to use (a re-run
    /// with the same token will not help); anything else is retried by a re-run.
    fn parts_failed(&mut self, e: &PartsError, shown: &str, size: u64, reason: String) {
        // The log line for the next agent: step, status, S3's code and message; no secrets.
        let mut reason = reason;
        if let Some(a) = &e.abort_failed {
            reason.push(' ');
            reason.push_str(&self.run.t(
                key!("cli.restore.parts_abort_failed"),
                &[("detail", a.clone())],
            ));
        }
        if e.denied {
            self.failed(
                Code::RestoreMediaFailed,
                key!("cli.error.restore_media_parts_denied"),
                &[
                    ("key", shown.to_string()),
                    ("bytes", size.to_string()),
                    ("reason", reason),
                    ("permission", Permission::WorkersR2StorageEdit.label()),
                ],
            );
            return;
        }
        let step = match e.step {
            Step::Keys => self.run.t(key!("cli.restore.parts_step_keys"), &[]),
            Step::Create => self.run.t(key!("cli.restore.parts_step_create"), &[]),
            Step::Part { number, count } => self.run.t(
                key!("cli.restore.parts_step_part"),
                &[("number", number.to_string()), ("count", count.to_string())],
            ),
            Step::Complete => self.run.t(key!("cli.restore.parts_step_complete"), &[]),
        };
        self.tally.retry += 1;
        self.failed(
            Code::RestoreMediaFailed,
            key!("cli.error.restore_media_parts_failed"),
            &[
                ("key", shown.to_string()),
                ("step", step),
                ("reason", reason),
            ],
        );
    }

    /// Says how many backup files no row names. A row whose variants cannot be read may own
    /// some of them, so then the line says so instead of calling them unlisted.
    fn unlisted(&mut self) {
        let count = self
            .manifest
            .objects
            .keys()
            .filter(|k| !self.seen.contains_key(*k) && !self.unreadable.contains(*k))
            .count();
        if count == 0 {
            return;
        }
        let k = if self.unreadable_rows == 0 {
            key!("cli.restore.media_unlisted")
        } else {
            key!("cli.restore.media_unlisted_unsure")
        };
        self.run.line(
            k,
            &[
                ("count", count.to_string()),
                ("rows", self.unreadable_rows.to_string()),
            ],
        );
    }

    fn all(&mut self, db: &Database) -> Result<(), Failure> {
        each_media_row(db, "id, r2_key, mime, bytes, variants_json", |row| {
            match row_keys(row) {
                Ok(keys) => {
                    for k in keys {
                        self.object(k)?;
                    }
                }
                Err(reason) => {
                    self.tally.failed += 1;
                    self.unreadable_rows += 1;
                    if let Some(k) = row.get("r2_key").and_then(serde_json::Value::as_str) {
                        self.unreadable.insert(k.to_string());
                    }
                    row_invalid(
                        self.run,
                        row,
                        &reason,
                        Code::RestoreMediaRowInvalid,
                        key!("cli.error.restore_media_row_invalid"),
                    );
                }
            }
            Ok(())
        })
        .map_err(|stop| match stop {
            RowsStop::Db(e) => self.run.api(&e),
            RowsStop::Stopped(f) => f,
        })
    }
}

/// The backup's manifest; without it no file can be verified, so the run stops before any
/// call that reads the database or R2.
fn manifest(run: &Run, root: &Path) -> Result<Manifest, Failure> {
    let path = root.join(MANIFEST);
    let fail = |reason: String| {
        Failure::new(
            Code::RestoreMediaNoBackup,
            run.cx.text,
            key!("cli.error.restore_media_no_backup"),
            &[("path", path.display().to_string()), ("reason", reason)],
        )
    };
    let text = fs::read_to_string(&path).map_err(|e| fail(e.to_string()))?;
    serde_json::from_str(&text).map_err(|e| fail(e.to_string()))
}

/// `blog restore --media [--from <dir>] [--yes]`. Progress goes to `out` as each object is
/// checked; nothing is deployed and nothing is written to the backup folder.
///
/// # Errors
/// [`Failure`] with a stable code: `restore.media_unconfirmed` after the plan (no `--yes`);
/// `restore.media_incomplete` when any object is missing, in conflict or failed (a re-run
/// retries what is left); a token problem stops the run with its own code.
pub fn run(
    client: &mut crate::cloudflare::Client,
    account_id: Option<&str>,
    opts: &Options,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let _lock = Lock::take(cx)?;
    let (st, site) = open(client, account_id, cx, out)?;
    let client: &crate::cloudflare::Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    super::remind_reset(&mut run);
    let dir = folder(opts.from.as_deref());
    let root = cx.dir.join(&dir).join("media");
    let pkg_dir = dir.clone();
    // A backup of a site with no media but installed packages has no media manifest.
    let manifest = match manifest(&run, &root) {
        Err(_) if crate::packages_backup::in_backup(&cx.dir.join(&dir)) => Manifest::default(),
        m => m?,
    };
    let db = Database::new(client, site.db_id.clone());
    migrations::check_ours(&db).map_err(|e| setup::migration_error(&run, e))?;
    run.line(key!("cli.restore.media_start"), &[("dir", dir)]);
    let mut m = Media {
        run: &mut run,
        site: &site,
        root,
        manifest,
        yes: opts.yes,
        tally: Tally::default(),
        seen: HashMap::new(),
        unreadable: HashSet::new(),
        unreadable_rows: 0,
        s3_keys: None,
    };
    m.all(&db)?;
    m.unlisted();
    let mut t = m.tally;
    // Installed packages' objects (`packages/`), counted in the same totals.
    let pkg = crate::packages_backup::restore(&mut run, &site, &db, &pkg_dir, opts.yes)?;
    t.failed += pkg.failed;
    t.retry += pkg.retry;
    if !opts.yes {
        run.line(
            key!("cli.restore.media_plan"),
            &[
                ("ready", t.ready.to_string()),
                ("bytes", t.ready_bytes.to_string()),
                ("missing", t.missing.to_string()),
                ("failed", t.failed.to_string()),
            ],
        );
        return Err(Failure::new(
            Code::RestoreMediaUnconfirmed,
            cx.text,
            key!("cli.error.restore_media_unconfirmed"),
            &[],
        ));
    }
    run.line(
        key!("cli.restore.media_done"),
        &[
            ("put", t.put.to_string()),
            ("bytes", t.put_bytes.to_string()),
            ("kept", t.kept.to_string()),
            ("missing", t.missing.to_string()),
            ("conflict", t.conflict.to_string()),
            ("failed", t.failed.to_string()),
            ("retry", t.retry.to_string()),
        ],
    );
    if t.missing + t.conflict + t.failed > 0 {
        let mut list = t.missing_keys.join(", ");
        let more = t.missing.saturating_sub(t.missing_keys.len() as u64);
        if more > 0 {
            list = run.t(
                key!("cli.backup.missing_more"),
                &[("list", list), ("more", more.to_string())],
            );
        }
        let k = if t.missing == 0 {
            key!("cli.error.restore_media_incomplete")
        } else {
            key!("cli.error.restore_media_missing_incomplete")
        };
        return Err(Failure::new(
            Code::RestoreMediaIncomplete,
            cx.text,
            k,
            &[
                ("missing", t.missing.to_string()),
                ("list", list),
                ("conflict", t.conflict.to_string()),
                ("failed", t.failed.to_string()),
                ("retry", t.retry.to_string()),
                ("bucket", site.bucket.clone()),
            ],
        ));
    }
    run.line(key!("cli.restore.media_complete"), &[]);
    Ok(())
}
