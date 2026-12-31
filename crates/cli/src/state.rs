//! `site.local.toml`: what `blog` created for this site on Cloudflare, so later commands
//! (`blog deploy`, `blog rollback`) know the names and ids. Git-ignored (`scripts/check`
//! fails if it is tracked).
//!
//! It never holds the API token, Worker secrets or the setup code: [`save`] refuses to write
//! text containing any secret it is given. Cloudflare stays the truth: `blog setup` looks every
//! resource up again (by what the Worker is bound to, else the id recorded here, else by name),
//! so a lost or stale file is never a problem.

use crate::cloudflare::ApiToken;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FILE: &str = "site.local.toml";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct D1State {
    pub name: String,
    pub id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct R2State {
    pub bucket: String,
}

/// A migration that failed, and the bookmark from before its run: the database may be half
/// migrated until it is restored to that bookmark.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedMigration {
    pub name: String,
    pub bookmark: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationsState {
    /// Every migration recorded in the database, in order.
    #[serde(default)]
    pub applied: Vec<String>,
    /// The bookmark taken before the last run that applied migrations: what
    /// `blog rollback --db <bookmark> --yes` restores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_bookmark: Option<String>,
    /// Set when a migration fails; while set, no migration runs and `last_bookmark` is
    /// never replaced. Cleared by `blog rollback --db` or `blog setup --clear-failed-migration`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<FailedMigration>,
}

/// One `blog deploy` run, written before anything changes and updated after each step, so
/// a run that stops halfway still says what it did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployRecord {
    /// UTC, `2026-11-28T10:15:00Z`.
    pub at: String,
    /// `started`, `migration_failed`, `failed` (nothing switched), `deployed`,
    /// `deployed_cron_failed` (serving, cron not set), `deploy_uncertain` (switch sent, the
    /// active version unreadable) or `rolled_back`.
    pub outcome: String,
    /// The Time Travel bookmark taken before anything changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark: Option<String>,
    /// The SQL export, relative to the site folder (`backups/...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub migrations: Vec<String>,
    /// The uploaded Worker version id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The version that served the site before this deploy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// `passed`, or what the smoke check saw when it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoke: Option<String>,
    /// Every migration the bundle contained: `blog rollback` compares it with `d1_migrations`
    /// before going back to this version. `None` in records older than this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_migrations: Option<Vec<String>>,
    /// `theme_push` (`blog theme push`), `theme_default` (`blog theme push --default`);
    /// `None` for `blog deploy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The `blog` release that deployed it, so its renderer: `blog posts rerender` refuses unless
    /// the site serves the release running it. `None` in records older than this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// The pushed theme this version serves; `None`: the embedded default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeRecord>,
    /// Cloudflare refused the `ratelimit` bindings, so this version shipped without them:
    /// the search and API write limits are off (the Worker allows and warns).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rate_limits_off: bool,
    /// Cloudflare's refusal of those bindings (status, codes, messages; secrets hidden).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limits_refusal: Option<String>,
    /// Versions that run this version's code with other secrets: Cloudflare makes one each time
    /// a secret changes (`deploy::same_code`). Newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub same_code: Vec<String>,
}

impl DeployRecord {
    /// Whether `version` is this deploy's code: its own upload, or a secret changed on it since.
    pub(crate) fn runs(&self, version: &str) -> bool {
        self.version.as_deref() == Some(version) || self.same_code.iter().any(|v| v == version)
    }
}

/// A pushed theme as a deploy record names it. Its files are kept in
/// `.blog/themes/<hash>/` (see `theme::store`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeRecord {
    pub name: String,
    pub version: String,
    /// `PushedTheme::hash`.
    pub hash: String,
}

/// One `blog rollback`: code (`kind = "version"`) or database (`kind = "database"`), or one
/// `blog restore` (`kind = "file"`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackRecord {
    pub at: String,
    pub kind: String,
    /// The version id or bookmark restored, or the `.sql` file.
    pub to: String,
    /// What it replaced: the version that was serving, or Time Travel's `previous_bookmark`
    /// (restoring that undoes the restore); for a file, the bookmark taken before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoke: Option<String>,
    /// `blog restore` only: `started`, `importing` (until the run ends), `upload_failed`,
    /// `import_failed`, `import_uncertain`, `migration_failed`, `count_mismatch`,
    /// `credentials_not_reset` or `restored`. Written before the import, so a run that dies
    /// halfway still names the bookmark that undoes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

/// A key `blog` copied from the site's `generated_keys` row to the Worker secret `name`. The
/// row goes only a while later ([`crate::generated_keys`]), and only if it still holds that
/// value: Cloudflare never shows a secret, so its hash is the one thing to compare with (of 32
/// random bytes, so it gives nothing away).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedKey {
    pub name: String,
    pub sha256: String,
    /// Unix ms.
    pub at: i64,
}

/// What the media part of a backup run copied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupMedia {
    /// Objects in the backup folder, verified (copied now or by an earlier run).
    pub objects: u64,
    pub bytes: u64,
    /// Rows whose object is not in R2.
    pub missing: u64,
    /// Objects refused or not copied: an unsafe key, a wrong size or checksum, a failed read.
    pub failed: u64,
}

/// The last `blog backup`: the same record goes to the site's `last_backup` setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRecord {
    /// Unix seconds.
    pub at: i64,
    pub database: bool,
    /// `None`: `--no-media`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<BackupMedia>,
    /// The database and every media object were copied (so `--no-media` is never complete).
    pub complete: bool,
}

/// Records kept per list; older ones are dropped.
pub const MAX_RECORDS: usize = 20;

/// The file's content. Plain values first, tables last (TOML requires it).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    /// Worker script name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// `https://host`, as stored in the site's `origin` setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Custom domain host, when the site has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// More hosts attached to the same Worker next to `domain` (sorted, no duplicates).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// `--keep-workers-dev`: the workers.dev address stays on once the domain serves.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_workers_dev: bool,
    /// Where setup asked Cloudflare to create the database and bucket (`region::Region`
    /// name); `None` for a site made before the choice existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// Public Turnstile site key (the secret is a Worker secret only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnstile_site_key: Option<String>,
    /// The version `blog setup` uploaded (503, no body): never a rollback target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder_version: Option<String>,
    /// Value of the script's `PLUMBLOG_SITE_ID` plain-text binding: marks the script as made
    /// by `blog` for this site, so setup never adopts someone else's Worker of the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_marker: Option<String>,
    /// The database's `site_id` setting (decoded), recorded by `blog setup`: `blog admin reset`
    /// changes nothing unless the database still carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<String>,
    /// The custom domain has served a version once: from then on it is the smoke target.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub domain_smoke_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d1: Option<D1State>,
    /// The plugin Worker's own D1 `<name>-jobs`; `None` for a blog made before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jobs_d1: Option<D1State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r2: Option<R2State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_backup: Option<BackupRecord>,
    /// The public key `blog backup` encrypts for (`blog backup key new`); its private half is
    /// never stored here (docs/decisions/2026-12-11-encrypted-backups.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_recipient: Option<String>,
    #[serde(default)]
    pub migrations: MigrationsState,
    /// Keys whose `generated_keys` row still has to go.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved_keys: Vec<MovedKey>,
    /// Newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deploys: Vec<DeployRecord>,
    /// Newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rollbacks: Vec<RollbackRecord>,
}

impl SiteState {
    /// Records the blog's database. What was recorded about migrations belongs to the one they
    /// ran on: its bookmark must never be aimed at another.
    pub(crate) fn set_d1(&mut self, d1: D1State) {
        if self.d1.as_ref().is_some_and(|old| old.id != d1.id) {
            self.migrations = MigrationsState::default();
        }
        self.d1 = Some(d1);
    }

    /// What stays when the folder takes over another blog: the account, the Worker's name (the
    /// same one) and the owner's backup key, without which the next backup would be written in
    /// the clear. All else is the blog left behind: its stores, addresses, marker, keys and
    /// history would be mixed into the new one.
    pub(crate) fn for_another_blog(self) -> Self {
        Self {
            account_id: self.account_id,
            worker: self.worker,
            backup_recipient: self.backup_recipient,
            ..Self::default()
        }
    }
}

/// Appends `item`, keeping the newest [`MAX_RECORDS`].
pub fn push_capped<T>(list: &mut Vec<T>, item: T) {
    list.push(item);
    if list.len() > MAX_RECORDS {
        list.drain(..list.len() - MAX_RECORDS);
    }
}

/// Why the file could not be read or written: `(path, reason)`.
#[derive(Debug)]
pub enum StateError {
    Unreadable(String, String),
    Unwritable(String, String),
}

#[must_use]
pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// The saved state; `None` if there is no file yet.
///
/// # Errors
/// [`StateError::Unreadable`] if the file exists but cannot be read or parsed.
pub fn load(dir: &Path) -> Result<Option<SiteState>, StateError> {
    let p = path(dir);
    let unreadable = |reason: String| StateError::Unreadable(p.display().to_string(), reason);
    let text = match fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unreadable(e.to_string())),
    };
    toml::from_str(&text)
        .map(Some)
        .map_err(|e| unreadable(e.message().to_string()))
}

/// Writes the state atomically (temp file, then rename) with mode 0600 on Unix, so a crash
/// leaves the old file or the new one, never half of one.
///
/// # Errors
/// [`StateError::Unwritable`]; also when the text would contain one of `secrets`, which
/// would be a bug, so nothing is written.
pub fn save(dir: &Path, state: &SiteState, secrets: &[&ApiToken]) -> Result<(), StateError> {
    let p = path(dir);
    let fail = |reason: String| StateError::Unwritable(p.display().to_string(), reason);
    let text = toml::to_string(state).map_err(|e| fail(e.to_string()))?;
    if secrets
        .iter()
        .any(|s| !s.expose().is_empty() && text.contains(s.expose()))
    {
        return Err(fail("refusing to write a secret value into it".into()));
    }
    let tmp = dir.join(format!(".{FILE}.{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        // A leftover temp file would keep its old mode: `mode` applies only on creation.
        let _ = fs::remove_file(&tmp);
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        // The renamed file keeps the temp file's 0600, even over an older, wider file.
        fs::rename(&tmp, &p)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        fail(e.to_string())
    })
}

/// Read-modify-write: loads the file as it is now, applies `change`, saves atomically and
/// returns what was saved. Callers hold the folder lock, so the only other writer is a person
/// editing the file; their edit survives because nothing writes back an older copy.
///
/// # Errors
/// As [`load`] and [`save`].
pub fn update(
    dir: &Path,
    secrets: &[&ApiToken],
    change: impl FnOnce(&mut SiteState),
) -> Result<SiteState, StateError> {
    let mut st = load(dir)?.unwrap_or_default();
    change(&mut st);
    save(dir, &st, secrets)?;
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("plumblog-state-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn round_trips_and_is_private() {
        let d = dir("rt");
        assert_eq!(load(&d).unwrap(), None);
        let s = SiteState {
            account_id: Some("acc1".into()),
            worker: Some("blog".into()),
            d1: Some(D1State {
                name: "blog".into(),
                id: "db-1".into(),
            }),
            migrations: MigrationsState {
                applied: vec!["0001_init.sql".into()],
                last_bookmark: Some("bm-1".into()),
                failed: Some(FailedMigration {
                    name: "0002_auth.sql".into(),
                    bookmark: "bm-1".into(),
                }),
            },
            ..SiteState::default()
        };
        save(&d, &s, &[]).unwrap();
        assert_eq!(load(&d).unwrap(), Some(s));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(path(&d)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // No temp file is left behind.
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_to_write_a_secret() {
        let d = dir("secret");
        let secret = ApiToken::new("s3cr3t-value").unwrap();
        let s = SiteState {
            worker: Some("s3cr3t-value".into()),
            ..SiteState::default()
        };
        assert!(matches!(
            save(&d, &s, &[&secret]),
            Err(StateError::Unwritable(..))
        ));
        assert!(!path(&d).exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// A folder set up before the plugin Worker existed reads, and its jobs D1 is just missing.
    #[test]
    fn a_file_from_before_the_plugin_worker_reads() {
        let d = dir("old");
        let old =
            "account_id = \"acc1\"\nworker = \"blog\"\n\n[d1]\nname = \"blog\"\nid = \"db-1\"\n";
        fs::write(path(&d), old).unwrap();
        let s = load(&d).unwrap().unwrap();
        assert_eq!(s.d1.unwrap().id, "db-1");
        assert_eq!(s.jobs_d1, None);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_broken_file_is_an_error_not_a_reset() {
        let d = dir("broken");
        fs::write(path(&d), "worker = [").unwrap();
        assert!(matches!(load(&d), Err(StateError::Unreadable(..))));
        let _ = fs::remove_dir_all(&d);
    }
}
