//! `blog backup`: the database (plumblog's dump, as `blog deploy --export` makes) and the media
//! (every R2 original and variant the `media` table lists) copied into `backups/`, with no
//! deploy. Restore is a separate command.
//!
//! Media land at `<dir>/media/<r2_key>` through a temp file and a rename, each checked
//! against the size D1 recorded and, when R2's `ETag` is a plain MD5, against that too.
//! `<dir>/media/manifest.json` records what was verified (key, bytes, SHA-256), written
//! after every object, so an interrupted run resumes and a finished one downloads nothing.

use crate::cloudflare::{ApiError, ApiErrorKind, Call, Client, Endpoint, ObjectError};
use crate::d1::{self, Database};
use crate::deploy::{BACKUP_DIR, Lock, Purpose, Site, start, utc};
use crate::setup::{Context, Failure, Run};
use crate::state::{BackupMedia, BackupRecord};
use crate::text::Code;
use crate::{migrations, packages_backup};
use md5::Digest;
use plumblog_auth::{base64url::hex, sha256::Sha256};
use plumblog_i18n::key;
use plumblog_model::api::MAX_STORED_OBJECT;
use plumblog_store::LAST_BACKUP_KEY;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Media rows read per D1 query.
const PAGE: u32 = 100;
/// The largest object copied: the largest the library stores, and a margin for a variant
/// that is a little larger than its original. Bodies stream through a file, never memory.
#[allow(clippy::cast_sign_loss)] // a positive constant
pub(crate) const MAX_OBJECT: u64 = MAX_STORED_OBJECT as u64 + 1024 * 1024;
pub(crate) const MANIFEST: &str = "manifest.json";
/// Temp files end with this; no media key may.
const PART: &str = ".blog-part";

/// What the owner asked for.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Skip the media.
    pub no_media: bool,
    /// Backup folder, relative to the site folder or absolute (default `backups`).
    pub out: Option<PathBuf>,
}

/// A media key becomes a path inside the backup folder, so it must be a plain relative path:
/// no empty, `.` or `..` segment (which also rules out an absolute path), no backslash, colon
/// or control character (Windows paths), and nothing that could collide with the manifest or
/// a temp file.
#[must_use]
pub fn safe_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 1024
        && key != MANIFEST
        && !key.ends_with(PART)
        && key
            .chars()
            .all(|c| !c.is_control() && c != '\\' && c != ':')
        && key
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Manifest {
    #[serde(default)]
    pub(crate) objects: BTreeMap<String, Entry>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
}

/// The temp file beside `path` (folders made, mode 0600, folders 0700), opened for writing.
fn create_part(path: &Path) -> std::io::Result<(fs::File, PathBuf)> {
    if let Some(dir) = path.parent() {
        let mut b = fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.create(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(PART);
    let tmp = PathBuf::from(tmp);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok((opts.open(&tmp)?, tmp))
}

/// Writes `bytes` to `path` through a temp file in the same folder and a rename, mode 0600
/// (folders 0700): a reader never sees half a file.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (mut file, tmp) = create_part(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    if let Err(e) = written.and_then(|()| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// A downloaded object waiting beside its final path; the file goes away unless kept.
struct Downloaded {
    file: fs::File,
    tmp: PathBuf,
    kept: bool,
    len: u64,
    sha: Sha256,
    md5: md5::Md5,
}

impl Downloaded {
    fn create(path: &Path) -> std::io::Result<Self> {
        use md5::Digest;
        let (file, tmp) = create_part(path)?;
        Ok(Self {
            file,
            tmp,
            kept: false,
            len: 0,
            sha: Sha256::new(),
            md5: md5::Md5::new(),
        })
    }

    /// Syncs the file and renames it to `path`.
    fn persist(mut self, path: &Path) -> std::io::Result<()> {
        self.file.sync_all()?;
        fs::rename(&self.tmp, path)?;
        self.kept = true;
        Ok(())
    }
}

impl Write for Downloaded {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use md5::Digest;
        let n = self.file.write(buf)?;
        self.sha.update(&buf[..n]);
        self.md5.update(&buf[..n]);
        self.len += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Drop for Downloaded {
    fn drop(&mut self) {
        if !self.kept {
            let _ = fs::remove_file(&self.tmp);
        }
    }
}

/// Counts and hashes what is written, keeping nothing (reads an object only to compare it).
#[derive(Default)]
pub(crate) struct HashSink {
    pub(crate) len: u64,
    pub(crate) sha: Sha256,
}

impl Write for HashSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.sha.update(buf);
        self.len += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Size and SHA-256 of a file, read in chunks.
pub(crate) fn hash_file(path: &Path) -> std::io::Result<(u64, String)> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut sha = Sha256::new();
    let mut chunk = vec![0u8; 256 * 1024];
    let mut len = 0u64;
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            return Ok((len, hex(&sha.finalize())));
        }
        sha.update(&chunk[..n]);
        len += n as u64;
    }
}

pub(crate) fn md5_hex(bytes: &[u8]) -> String {
    use md5::{Digest, Md5};
    hex(&Md5::digest(bytes))
}

/// A single-part upload's `ETag` is the MD5 of the bytes: exactly 32 hex digits. A multipart
/// `ETag` carries `-<parts>`, and anything else is not a checksum of the bytes.
fn plain_md5(etag: &str) -> Option<&str> {
    (etag.len() == 32 && etag.bytes().all(|b| b.is_ascii_hexdigit())).then_some(etag)
}

/// Why a media row's keys cannot be read; each is a sentence in `locales/` (`cli.backup.reason_*`).
pub(crate) enum RowReason {
    NoKey,
    NoBytes,
    /// The JSON parser's message: raw detail, not prose.
    VariantsUnreadable(String),
    VariantsNotList,
    VariantNoKey,
    VariantNoBytes,
}

impl RowReason {
    pub(crate) fn render(&self, text: &crate::text::Text) -> String {
        match self {
            Self::NoKey => text.t(key!("cli.backup.reason_no_r2_key"), &[]),
            Self::NoBytes => text.t(key!("cli.backup.reason_no_bytes"), &[]),
            Self::VariantsUnreadable(e) => text.t(
                key!("cli.backup.reason_variants_unreadable"),
                &[("detail", e.clone())],
            ),
            Self::VariantsNotList => text.t(key!("cli.backup.reason_variants_not_list"), &[]),
            Self::VariantNoKey => text.t(key!("cli.backup.reason_variant_no_key"), &[]),
            Self::VariantNoBytes => text.t(key!("cli.backup.reason_variant_no_bytes"), &[]),
        }
    }
}

/// One R2 object a media row names.
pub(crate) struct ObjectKey {
    pub(crate) key: String,
    /// The size D1 records.
    pub(crate) bytes: u64,
    /// The row's (or the variant's own) `mime`, when the query selected it.
    pub(crate) mime: Option<String>,
}

/// The keys one media row names: the original, then its variants.
pub(crate) fn row_keys(row: &serde_json::Map<String, Value>) -> Result<Vec<ObjectKey>, RowReason> {
    let key = row
        .get("r2_key")
        .and_then(Value::as_str)
        .ok_or(RowReason::NoKey)?;
    let bytes = row
        .get("bytes")
        .and_then(Value::as_u64)
        .ok_or(RowReason::NoBytes)?;
    let mime = |v: &serde_json::Map<String, Value>| {
        v.get("mime").and_then(Value::as_str).map(str::to_string)
    };
    let mut keys = vec![ObjectKey {
        key: key.to_string(),
        bytes,
        mime: mime(row),
    }];
    let variants: Value = serde_json::from_str(
        row.get("variants_json")
            .and_then(Value::as_str)
            .unwrap_or("[]"),
    )
    .map_err(|e| RowReason::VariantsUnreadable(e.to_string()))?;
    for v in variants.as_array().ok_or(RowReason::VariantsNotList)? {
        let key = v
            .get("key")
            .and_then(Value::as_str)
            .ok_or(RowReason::VariantNoKey)?;
        let bytes = v
            .get("bytes")
            .and_then(Value::as_u64)
            .ok_or(RowReason::VariantNoBytes)?;
        keys.push(ObjectKey {
            key: key.to_string(),
            bytes,
            mime: v.as_object().and_then(mime),
        });
    }
    Ok(keys)
}

/// Why paging through the media table stopped early.
pub(crate) enum RowsStop {
    /// The D1 query failed.
    Db(ApiError),
    /// The per-row step said stop.
    Stopped(Failure),
}

/// Every media row (`columns` selected, `id` included), a page at a time in `id` order, so a
/// row added meanwhile is simply the next page's.
pub(crate) fn each_media_row(
    db: &Database,
    columns: &str,
    mut each: impl FnMut(&serde_json::Map<String, Value>) -> Result<(), Failure>,
) -> Result<(), RowsStop> {
    let mut after: u64 = 0;
    loop {
        let sql =
            format!("SELECT {columns} FROM media WHERE id > {after} ORDER BY id LIMIT {PAGE}");
        let rows = db.rows(&sql, &[]).map_err(RowsStop::Db)?;
        let Some(last) = rows
            .last()
            .and_then(|r| r.get("id"))
            .and_then(Value::as_u64)
        else {
            return Ok(());
        };
        for row in &rows {
            each(row).map_err(RowsStop::Stopped)?;
        }
        after = last;
        if rows.len() < PAGE as usize {
            return Ok(());
        }
    }
}

/// Prints why a media row's keys cannot be read; the caller counts it as failed.
pub(crate) fn row_invalid(
    run: &mut Run,
    row: &serde_json::Map<String, Value>,
    reason: &RowReason,
    code: Code,
    message: plumblog_i18n::Key,
) {
    let id = row.get("id").map_or_else(String::new, ToString::to_string);
    let reason = reason.render(run.cx.text);
    problem(run, code, message, &[("id", id), ("reason", reason)]);
}

/// Counts of one media pass.
#[derive(Default)]
struct Tally {
    copied: u64,
    kept: u64,
    bytes: u64,
    missing: u64,
    failed: u64,
    /// The first [`MISSING_SHOWN`] missing keys, as shown.
    missing_keys: Vec<String>,
}

/// Missing keys named one by one; a wrong path or bucket makes every object missing, and
/// thousands of lines would hide the summary.
pub(crate) const MISSING_SHOWN: usize = 20;

impl Tally {
    fn record(&self) -> BackupMedia {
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
fn media(run: &mut Run, site: &Site, db: &Database, dir: &str) -> (Tally, Option<Failure>) {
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

/// The backup folder as given (`--out`, `restore --from`), without a trailing slash; `backups`
/// when none is.
pub(crate) fn folder(given: Option<&Path>) -> String {
    given.map_or_else(
        || BACKUP_DIR.to_string(),
        |p| {
            let s = p.to_string_lossy();
            let t = s.trim_end_matches('/');
            if t.is_empty() {
                s.into_owned()
            } else {
                t.to_string()
            }
        },
    )
}

/// `{at, database, media, complete}`, the setting's value.
fn record_json(r: &BackupRecord) -> String {
    json!({
        "at": r.at,
        "database": r.database,
        "media": r.media.map(|m| json!({
            "objects": m.objects, "bytes": m.bytes, "missing": m.missing, "failed": m.failed,
        })),
        "complete": r.complete,
    })
    .to_string()
}

/// Keeps the record in `site.local.toml` and in the site's `last_backup` setting.
fn record(run: &mut Run, db: &Database, rec: BackupRecord) -> Result<(), Failure> {
    run.update(|s| s.last_backup = Some(rec))?;
    d1::put_setting(db, LAST_BACKUP_KEY, &record_json(&rec), run.cx.now_ms)
        .map_err(|e| run.api(&e))?;
    run.line(key!("cli.backup.recorded"), &[]);
    Ok(())
}

/// `blog backup`. Progress goes to `out` as each step finishes.
///
/// # Errors
/// [`Failure`] with a stable code. `backup.incomplete` means the run finished but some media
/// file failed: the lines above name them, and a re-run retries only those.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &Options,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let _lock = Lock::take(cx)?;
    let (st, site) = start(client, account_id, cx)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    locked(&mut run, &site, opts).map(drop)
}

/// The backup itself, for a command that already holds the lock and has the site
/// (`blog media clean` backs up first). Returns the backup folder, as given (relative to the
/// site folder unless absolute).
///
/// # Errors
/// As [`run`].
pub(crate) fn locked(run: &mut Run, site: &Site, opts: &Options) -> Result<String, Failure> {
    let cx = run.cx;
    let client = run.client;
    crate::restore::remind_reset(run);
    let dir = folder(opts.out.as_deref());
    let (_, stamp) = utc(cx.now_ms);
    run.line(key!("cli.backup.warning"), &[]);
    let db = Database::new(client, site.db_id.clone());
    let mark = migrations::bookmark(&db, client).map_err(|e| run.api(&e))?;
    run.line(key!("cli.backup.bookmark"), &[("bookmark", mark.clone())]);
    crate::dump::export(run, site, &db, &mark, &stamp, &dir, Purpose::Backup)?;
    let (tally, stopped) = if opts.no_media {
        run.line(key!("cli.backup.media_skipped"), &[]);
        (None, None)
    } else {
        let (t, stopped) = media(run, site, &db, &dir);
        (Some(t), stopped)
    };
    let media = tally.as_ref().map(Tally::record);
    let complete = stopped.is_none() && media.is_some_and(|m| m.failed == 0 && m.missing == 0);
    let rec = BackupRecord {
        at: cx.now_ms.div_euclid(1000),
        database: true,
        media,
        complete,
    };
    let saved = record(run, &db, rec);
    if let Some(f) = stopped {
        // The run stopped early: its own error is the one to show.
        if let Err(e) = saved {
            let _ = writeln!(run.out, "{}", cx.text.error_line(e.code, &e.message));
        }
        return Err(f);
    }
    let Some(t) = tally else {
        run.line(key!("cli.backup.database_only"), &[]);
        return saved.map(|()| dir);
    };
    run.line(
        key!("cli.backup.media_done"),
        &[
            ("objects", (t.copied + t.kept).to_string()),
            ("bytes", t.bytes.to_string()),
            ("copied", t.copied.to_string()),
            ("kept", t.kept.to_string()),
        ],
    );
    saved?;
    if t.failed > 0 || t.missing > 0 {
        let mut list = t.missing_keys.join(", ");
        let more = t.missing.saturating_sub(t.missing_keys.len() as u64);
        if more > 0 {
            list = run.t(
                key!("cli.backup.missing_more"),
                &[("list", list), ("more", more.to_string())],
            );
        }
        let k = if t.missing == 0 {
            key!("cli.error.backup_incomplete")
        } else {
            key!("cli.error.backup_missing")
        };
        return Err(Failure::new(
            Code::BackupIncomplete,
            cx.text,
            k,
            &[
                ("failed", t.failed.to_string()),
                ("missing", t.missing.to_string()),
                ("objects", (t.copied + t.kept).to_string()),
                ("list", list),
            ],
        ));
    }
    run.line(key!("cli.backup.complete"), &[]);
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_object_cap_holds_a_file_at_the_largest_stored_object() {
        // A file at the library's cap must not be refused; the margin is only for a larger variant.
        assert_eq!(MAX_STORED_OBJECT, 5 * 1024 * 1024 * 1024);
        assert_eq!(MAX_OBJECT, 5 * 1024 * 1024 * 1024 + 1024 * 1024);
    }

    #[test]
    fn keys_must_be_plain_relative_paths() {
        for ok in ["media/abc_-/photo.jpg", "media/a/b c.png", "a/b"] {
            assert!(safe_key(ok), "{ok}");
        }
        // A cleaned item (anonymity mode) lives under its own prefix, original and sizes.
        let clean = "media-clean/AbCdEfGhIjKlMnOpQrSt_-/0123456789abcdef.jpg";
        let size = format!("media-clean/x/0123456789abcdef-480-{}.avif", "a".repeat(64));
        assert!(safe_key(clean) && safe_key(&size));
        let variants = format!(r#"[{{"key":"{size}","bytes":3,"mime":"image/avif","width":480}}]"#);
        let row = serde_json::json!({
            "r2_key": clean,
            "bytes": 5,
            "mime": "image/jpeg",
            "variants_json": variants,
        });
        let keys: Vec<String> = row_keys(row.as_object().unwrap())
            .unwrap_or_else(|_| panic!("a media-clean row is readable"))
            .into_iter()
            .map(|k| k.key)
            .collect();
        assert_eq!(keys, vec![clean.to_owned(), size]);
        for bad in [
            "",
            "/etc/passwd",
            "media/../x",
            "../x",
            "media//x",
            "media/./x",
            "media\\x",
            "C:/x",
            "media/x\n",
            "manifest.json",
            "media/x.blog-part",
            "media/",
        ] {
            assert!(!safe_key(bad), "{bad:?}");
        }
    }

    #[test]
    fn only_a_plain_md5_etag_is_a_checksum() {
        assert!(plain_md5("d41d8cd98f00b204e9800998ecf8427e").is_some());
        assert!(plain_md5("d41d8cd98f00b204e9800998ecf8427e-3").is_none());
        assert!(plain_md5("abc").is_none());
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
    }
}
