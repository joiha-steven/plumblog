//! `blog backup key new` and `blog backup key push` (docs/decisions/2026-12-11-encrypted-backups.md):
//! the key pair encrypted backups are made for. The private key goes once to a file the owner
//! keeps; only the public key is stored, in `site.local.toml` and on the site.

use crate::cloudflare::Client;
use crate::d1::{self, Database};
use crate::deploy::{BACKUP_DIR, Lock, start};
use crate::seal::{PublicKey, SecretKey};
use crate::setup::{Context, Failure, Run};
use crate::text::Code;
use plumblog_i18n::key;
use plumblog_store::BACKUP_RECIPIENT_KEY;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

/// `path` without `.` and `..` parts, as far as the text says (a missing folder cannot be
/// resolved); the parts that exist are resolved through links first.
fn plain_path(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    // The longest part that exists, resolved; the rest appended as written.
    let mut base = out.clone();
    let mut rest = Vec::new();
    while !base.exists() {
        match (base.file_name().map(ToOwned::to_owned), base.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                base = parent.to_path_buf();
            }
            _ => return out,
        }
    }
    let mut real = base.canonicalize().unwrap_or(base);
    for name in rest.iter().rev() {
        real.push(name);
    }
    real
}

/// Whether `file` (relative to the site folder or absolute) is inside the backups folder.
#[must_use]
pub fn inside_backups(dir: &Path, file: &Path) -> bool {
    let backups = plain_path(&dir.join(BACKUP_DIR));
    plain_path(&dir.join(file)).starts_with(backups)
}

/// Creates `path` with mode 0600, never over an existing file.
fn create_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    let written = f.write_all(text.as_bytes()).and_then(|()| f.sync_all());
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

/// `blog backup key new --out <file>`: the private key written first (a key the state names but
/// nobody holds would make every next backup unreadable), then the public key saved.
///
/// # Errors
/// `backup.key_in_backups`, `backup.key_exists`, `backup.key_unwritable`, or the state file's.
pub fn new_key(out_file: &Path, cx: &Context, out: &mut dyn Write) -> Result<(), Failure> {
    let _lock = Lock::take(cx)?;
    let shown = out_file.display().to_string();
    let fail = |code, k, reason: String| {
        Failure::new(
            code,
            cx.text,
            k,
            &[("path", shown.clone()), ("reason", reason)],
        )
    };
    if inside_backups(cx.dir, out_file) {
        let k = key!("cli.error.backup_key_in_backups");
        return Err(fail(Code::BackupKeyInBackups, k, String::new()));
    }
    let path = cx.dir.join(out_file);
    let unwritable = |e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            fail(
                Code::BackupKeyExists,
                key!("cli.error.backup_key_exists"),
                String::new(),
            )
        } else {
            let k = key!("cli.error.backup_key_unwritable");
            fail(Code::BackupKeyUnwritable, k, e.to_string())
        }
    };
    let secret = SecretKey::generate().map_err(unwritable)?;
    create_private(&path, &secret.text()).map_err(unwritable)?;
    let public = secret.public();
    crate::state::update(cx.dir, &[], |s| s.backup_recipient = Some(public.text()))
        .map_err(|e| crate::setup::state_failure(&e, cx.text))?;
    let say = |out: &mut dyn Write, k, args: &[(&str, String)]| {
        let _ = writeln!(out, "{}", cx.text.t(k, args));
    };
    say(
        out,
        key!("cli.backup.key_created"),
        &[("file", shown.clone())],
    );
    let fp = ("fingerprint", public.fingerprint());
    say(
        out,
        key!("cli.backup.key_public"),
        &[fp.clone(), ("public", public.text())],
    );
    say(out, key!("cli.backup.key_warning"), &[]);
    say(out, key!("cli.backup.key_next"), &[]);
    Ok(())
}

/// The public key `site.local.toml` names, if any (checked by [`configured`] first).
#[must_use]
pub(crate) fn recipient(run: &Run) -> Option<PublicKey> {
    run.state
        .backup_recipient
        .as_deref()
        .and_then(PublicKey::parse)
}

/// As [`recipient`], but a value that is not a key fails: a backup never goes out plain
/// because a hand edit broke the key.
///
/// # Errors
/// `backup.key_invalid`.
pub(crate) fn configured(run: &Run) -> Result<Option<PublicKey>, Failure> {
    match run.state.backup_recipient.as_deref() {
        None => Ok(None),
        Some(t) => PublicKey::parse(t).map(Some).ok_or_else(|| {
            let k = key!("cli.error.backup_key_invalid");
            Failure::new(Code::BackupKeyInvalid, run.cx.text, k, &[])
        }),
    }
}

/// `blog backup key push`: the public key from `site.local.toml` into the site's hidden
/// `backup_recipient` setting, through D1 (the Cloudflare token, the owner's alone).
///
/// # Errors
/// `backup.key_none`, or the token check's or D1's own error.
pub fn push(
    client: &mut Client,
    account_id: Option<&str>,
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
    let Some(public) = configured(&run)? else {
        return Err(Failure::new(
            Code::BackupKeyNone,
            cx.text,
            key!("cli.error.backup_key_none"),
            &[],
        ));
    };
    let db = Database::new(client, site.db_id.clone());
    let value = serde_json::Value::String(public.text()).to_string();
    d1::put_setting(&db, BACKUP_RECIPIENT_KEY, &value, cx.now_ms).map_err(|e| run.api(&e))?;
    run.line(
        key!("cli.backup.key_pushed"),
        &[("fingerprint", public.fingerprint())],
    );
    Ok(())
}
