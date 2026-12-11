//! Encrypted backups in `blog restore` (docs/decisions/2026-12-11-encrypted-backups.md): a
//! `.sql.enc` file or weekly part is opened in memory with the owner's private key
//! (`--key-file`, or the key itself in `PLUMBLOG_BACKUP_KEY`); nothing decrypted touches the
//! disk. A plain file reads exactly as before.

use super::Options;
use crate::seal::{MAGIC, OpenError, Opener, SecretKey, open, open_error};
use crate::setup::{Context, Failure, printable};
use crate::text::{Code, Text};
use plumblog_i18n::key;
use std::io::Read;

/// The private key text (from `PLUMBLOG_BACKUP_KEY`) never reaches a log or a panic message.
impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("file", &self.file)
            .field("yes", &self.yes)
            .field("bundle", &self.bundle)
            .field("build", &self.build)
            .field("release", &self.release)
            .field("allow_other_site", &self.allow_other_site)
            .field("from_site_backup", &self.from_site_backup)
            .field("key_file", &self.key_file)
            .field("key_text", &self.key_text.as_ref().map(|_| "<hidden>"))
            .finish()
    }
}

/// The environment variable that may hold the key itself (for a scheduled restore check).
pub const KEY_ENV: &str = "PLUMBLOG_BACKUP_KEY";

/// The key given, if any: `--key-file` first, else the environment's.
///
/// # Errors
/// `restore.key_unreadable` when the file cannot be read or neither holds a key.
pub(super) fn key(cx: &Context, opts: &Options) -> Result<Option<SecretKey>, Failure> {
    let (source, text) = match (&opts.key_file, &opts.key_text) {
        (Some(f), _) => {
            let shown = f.display().to_string();
            let t = std::fs::read_to_string(cx.dir.join(f))
                .map_err(|e| unreadable(cx.text, &shown, e.to_string()))?;
            (shown, t)
        }
        (None, Some(t)) => (KEY_ENV.to_string(), t.clone()),
        (None, None) => return Ok(None),
    };
    SecretKey::parse(&text).map(Some).ok_or_else(|| {
        let reason = cx.text.t(key!("cli.restore.key_reason_not_key"), &[]);
        unreadable(cx.text, &source, reason)
    })
}

fn unreadable(text: &Text, source: &str, reason: String) -> Failure {
    let args = [("source", printable(source)), ("reason", reason)];
    Failure::new(
        Code::RestoreKeyUnreadable,
        text,
        key!("cli.error.restore_key_unreadable"),
        &args,
    )
}

/// What an encrypted file failing to open means, for `path` as shown.
pub(super) fn failure(text: &Text, path: &str, e: &std::io::Error) -> Failure {
    let (code, k) = match open_error(e) {
        Some(OpenError::WrongKey) => return wrong_key(text, path, None),
        Some(OpenError::Truncated) => (
            Code::RestoreEncryptedTruncated,
            key!("cli.error.restore_encrypted_truncated"),
        ),
        Some(OpenError::Damaged) => (
            Code::RestoreEncryptedDamaged,
            key!("cli.error.restore_encrypted_damaged"),
        ),
        None => {
            let args = [("path", path.to_string()), ("reason", e.to_string())];
            return Failure::new(
                Code::RestoreUnreadable,
                text,
                key!("cli.error.restore_unreadable"),
                &args,
            );
        }
    };
    Failure::new(code, text, k, &[("path", path.to_string())])
}

/// The fingerprint `blog backup` puts in a sealed file's name (`<utc>-<db>.<fp>.sql.enc`).
fn name_fingerprint(path: &str) -> Option<&str> {
    let name = std::path::Path::new(path).file_name()?.to_str()?;
    let (_, fp) = name.strip_suffix(".sql.enc")?.rsplit_once('.')?;
    (fp.len() == 16
        && fp
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then_some(fp)
}

/// "Made for another key": the key the file's name says it needs and the one `given`, each
/// "unknown" when not known.
fn wrong_key(text: &Text, path: &str, given: Option<&SecretKey>) -> Failure {
    let unknown = || text.t(key!("cli.restore.key_unknown"), &[]);
    let want = name_fingerprint(path).map_or_else(unknown, str::to_string);
    let got = given.map_or_else(unknown, |k| k.public().fingerprint());
    let args = [("path", path.to_string()), ("want", want), ("got", got)];
    let k = key!("cli.error.restore_wrong_key");
    Failure::new(Code::RestoreWrongKey, text, k, &args)
}

/// The key, or the plain "pass a key" failure for encrypted `path`.
pub(super) fn needed(cx: &Context, opts: &Options, path: &str) -> Result<SecretKey, Failure> {
    key(cx, opts)?.ok_or_else(|| {
        let args = [("path", path.to_string())];
        Failure::new(
            Code::RestoreKeyNeeded,
            cx.text,
            key!("cli.error.restore_key_needed"),
            &args,
        )
    })
}

/// One sealed weekly part, opened in memory. The key was matched against the manifest's
/// fingerprint first, so a first block that fails is damage, not another key.
pub(super) fn open_part(
    text: &Text,
    key: &SecretKey,
    path: &str,
    body: &[u8],
) -> Result<Vec<u8>, Failure> {
    open(body, key).map_err(|e| match open_error(&e) {
        Some(OpenError::WrongKey) => {
            let damaged = std::io::Error::new(std::io::ErrorKind::InvalidData, OpenError::Damaged);
            failure(text, path, &damaged)
        }
        _ => failure(text, path, &e),
    })
}

/// The file's bytes: as they are, or decrypted chunk by chunk as they are read when sealed.
///
/// # Errors
/// `restore.unreadable`, a missing or unreadable key, or the file failing to open.
pub(super) fn read(cx: &Context, opts: &Options, shown: &str) -> Result<Vec<u8>, Failure> {
    let io = |e: std::io::Error| failure(cx.text, shown, &e);
    let mut f = std::fs::File::open(cx.dir.join(&opts.file)).map_err(io)?;
    let mut head = Vec::with_capacity(MAGIC.len());
    (&mut f)
        .take(MAGIC.len() as u64)
        .read_to_end(&mut head)
        .map_err(io)?;
    let mut out = Vec::new();
    if head != MAGIC {
        out.extend_from_slice(&head);
        f.read_to_end(&mut out).map_err(io)?;
        return Ok(out);
    }
    let key = needed(cx, opts, shown)?;
    Opener::new(std::io::BufReader::new(f), &key)
        .and_then(|mut o| o.read_to_end(&mut out))
        .map_err(|e| match open_error(&e) {
            Some(OpenError::WrongKey) => wrong_key(cx.text, shown, Some(&key)),
            _ => io(e),
        })?;
    Ok(out)
}
