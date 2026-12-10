//! `blog backup`: the database (plumblog's dump, as `blog deploy --export` makes) and the media
//! (every R2 original and variant the `media` table lists) copied into `backups/`, with no
//! deploy. Restore is a separate command.
//!
//! Media land at `<dir>/media/<r2_key>` through a temp file and a rename, each checked
//! against the size D1 recorded and, when R2's `ETag` is a plain MD5, against that too.
//! `<dir>/media/manifest.json` records what was verified (key, bytes, SHA-256), written
//! after every object, so an interrupted run resumes and a finished one downloads nothing.

use crate::cloudflare::{ApiError, Client};
use crate::d1::{self, Database};
use crate::deploy::{BACKUP_DIR, Lock, Purpose, Site, start, utc};
use crate::migrations;
use crate::setup::{Context, Failure, Run};
use crate::state::BackupRecord;
use crate::text::Code;
use plumblog_auth::{base64url::hex, sha256::Sha256};
use plumblog_i18n::key;
use plumblog_model::api::MAX_STORED_OBJECT;
use plumblog_store::LAST_BACKUP_KEY;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub mod key;
/// Media rows read per D1 query.
mod media;
pub(crate) use media::{MISSING_SHOWN, problem, stops_run};
use media::{Tally, media};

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
    let to = key::configured(run)?;
    crate::dump::export(run, site, &db, &mark, &stamp, &dir, Purpose::Backup)?;
    match to {
        Some(k) => run.line(
            key!("cli.backup.sealed"),
            &[("fingerprint", k.fingerprint())],
        ),
        None => run.line(key!("cli.backup.plain"), &[]),
    }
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
