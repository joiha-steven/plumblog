//! `blog restore --from-site-backup [<run>]`: the weekly backup plugin's dump, read from the
//! media bucket under `_plumblog/backups/<run>/` (`part-00001.sql`, ... and `manifest.json`,
//! written last, so a run without it never counts). Every part is checked against the manifest
//! (size, SHA-256) and the totals (bytes, row counts) before the file is saved as
//! `backups/<run>-<database>.sql` (0600, through a temp file and a rename); the restore then
//! goes on exactly as for that file. Nothing is changed before the check passes. A run the job
//! encrypted (`part-00001.sql.enc`, `encrypted` in the manifest) is opened in memory with the
//! owner's key and never saved (`super::sealed`).

use super::{Dump, Options, Tok, checked, is_word, read_file, sealed, statements, table_at};
use crate::backup::{folder, write_atomic};
use crate::cloudflare::{Call, Endpoint, ObjectError};
use crate::deploy::Site;
use crate::seal::SecretKey;
use crate::setup::Context;
use crate::setup::{Failure, Run, printable};
use crate::text::Code;
use plumblog_auth::base64url::hex;
use plumblog_auth::sha256::sha256;
use plumblog_i18n::{Key, key};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Where the plugin keeps its runs, in the media bucket (never served, never in `blog backup`).
pub const PREFIX: &str = "_plumblog/backups/";
const MANIFEST: &str = "manifest.json";
/// The line before the plugin's orphan cleanup (`DELETE ... NOT IN (SELECT ...)` per foreign
/// key): the dump is read over many cron runs, so a child row may outlive its parent.
pub const RECONCILE: &str = "\n-- reconcile\n";
const MAX_MANIFEST: u64 = 1024 * 1024;
/// The plugin writes parts of about 1 MiB; a larger claim is not its output.
const MAX_PART: u64 = 16 * 1024 * 1024;
const LIST_PAGE: u32 = 1000;

#[derive(Deserialize)]
pub(crate) struct Manifest {
    format: u64,
    run: String,
    bytes: u64,
    parts: Vec<Part>,
    /// Rows per table, as the dump's own `-- rows` lines say.
    #[serde(default)]
    pub(crate) rows: BTreeMap<String, u64>,
    #[serde(default)]
    sequences: BTreeMap<String, i64>,
    verified: Verified,
    /// Parts sealed for the key whose fingerprint `recipient` is.
    #[serde(default)]
    encrypted: bool,
    #[serde(default)]
    recipient: String,
}

#[derive(Deserialize)]
struct Part {
    name: String,
    bytes: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct Verified {
    ok: bool,
}

/// The tables the plugin's orphan cleanup deletes from, when the dump ends with it: the
/// marker line, then `DELETE FROM <table>` statements without string literals, then only
/// `CREATE` statements (the job writes indexes, views and triggers after the cleanup, so no
/// trigger fires on it) before the trailer's comment lines; otherwise none. A post holding the
/// marker line inside its text is followed by more than that, so it never counts. Only these
/// tables may come back short.
#[must_use]
pub fn reconciled(text: &str) -> Vec<String> {
    let Some(at) = text.rfind(RECONCILE) else {
        return Vec::new();
    };
    let Ok(sts) = statements(&text[at + RECONCILE.len()..]) else {
        return Vec::new();
    };
    let deletes = sts
        .iter()
        .take_while(|st| is_word(st.first(), "DELETE"))
        .count();
    if !sts[deletes..]
        .iter()
        .all(|st| is_word(st.first(), "CREATE"))
    {
        return Vec::new();
    }
    let mut tables = Vec::new();
    for st in &sts[..deletes] {
        let target = is_word(st.get(1), "FROM")
            .then(|| table_at(st, 2))
            .flatten();
        match target {
            Some((t, _)) if !st.iter().any(|t| matches!(t, Tok::Str(_))) => tables.push(t),
            _ => return Vec::new(),
        }
    }
    tables.sort();
    tables.dedup();
    tables
}

/// `20261206T030000Z`: a run id as the plugin names them (the UTC time it started).
fn is_run(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 16
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'T'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'Z'
}

fn object(site: &Site, key: &str) -> Call {
    Call::new(Endpoint::R2ObjectGet)
        .param("bucket_name", site.bucket.clone())
        .param("object_key", key)
}

/// The finished runs (those with a manifest), oldest first.
fn finished_runs(run: &Run, site: &Site) -> Result<Vec<String>, Failure> {
    let call = Call::new(Endpoint::R2ObjectList)
        .param("bucket_name", site.bucket.clone())
        .query("prefix", PREFIX);
    let listed = run
        .client
        .call_all(&call, LIST_PAGE, None)
        .map_err(|e| run.api(&e))?;
    let mut runs: Vec<String> = listed
        .iter()
        .filter_map(|o| o.get("key").and_then(Value::as_str))
        .filter_map(|k| k.strip_prefix(PREFIX)?.strip_suffix(MANIFEST))
        .filter_map(|r| r.strip_suffix('/'))
        .filter(|r| is_run(r))
        .map(str::to_owned)
        .collect();
    runs.sort();
    runs.dedup();
    Ok(runs)
}

/// The run asked for (`""`: the newest finished one).
fn pick(run: &Run, site: &Site, wanted: &str) -> Result<String, Failure> {
    let runs = finished_runs(run, site)?;
    let text = run.cx.text;
    if wanted.is_empty() {
        return runs.last().cloned().ok_or_else(|| {
            Failure::new(
                Code::RestoreSiteBackupMissing,
                text,
                key!("cli.error.restore_site_backup_none"),
                &[("prefix", PREFIX.to_string())],
            )
        });
    }
    if runs.iter().any(|r| r == wanted) {
        return Ok(wanted.to_string());
    }
    let list = if runs.is_empty() {
        "-".to_string()
    } else {
        runs.join(", ")
    };
    Err(Failure::new(
        Code::RestoreSiteBackupMissing,
        text,
        key!("cli.error.restore_site_backup_missing"),
        &[("run", printable(wanted)), ("runs", list)],
    ))
}

/// One object's bytes, `None` when R2 has none.
fn get(run: &Run, site: &Site, key: &str, max: u64) -> Result<Option<Vec<u8>>, Failure> {
    run.client
        .get_object_into(&object(site, key), max, &|| Ok(Vec::new()))
        .map(|got| got.map(|(b, _)| b))
        .map_err(|e| run.api(&ObjectError::api(e)))
}

/// A run failing its check, with the reason in the owner's language.
struct Check<'a, 'b> {
    run: &'a Run<'b>,
    id: &'a str,
}

impl Check<'_, '_> {
    fn corrupt(&self, k: Key, args: &[(&str, String)]) -> Failure {
        let reason = self.run.t(k, args);
        Failure::new(
            Code::RestoreSiteBackupCorrupt,
            self.run.cx.text,
            key!("cli.error.restore_site_backup_corrupt"),
            &[("run", self.id.to_string()), ("reason", reason)],
        )
    }

    /// The manifest, read and checked against itself: format 1, this run, verified, parts
    /// named in order, each at most [`MAX_PART`], and their sizes adding up to `bytes`.
    fn manifest(&self, site: &Site) -> Result<Manifest, Failure> {
        let key = format!("{PREFIX}{}/{MANIFEST}", self.id);
        let unreadable = |detail: String| {
            self.corrupt(
                key!("cli.restore.site_reason_unreadable"),
                &[("detail", printable(&detail))],
            )
        };
        let bytes = get(self.run, site, &key, MAX_MANIFEST)?
            .ok_or_else(|| unreadable(MANIFEST.to_string()))?;
        let m: Manifest = serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
        if m.format != 1 || m.run != self.id {
            return Err(self.corrupt(
                key!("cli.restore.site_reason_format"),
                &[
                    ("format", m.format.to_string()),
                    ("other", printable(&m.run)),
                ],
            ));
        }
        if !m.verified.ok {
            return Err(self.corrupt(key!("cli.restore.site_reason_unverified"), &[]));
        }
        for (i, p) in m.parts.iter().enumerate() {
            let enc = if m.encrypted { ".enc" } else { "" };
            if p.name != format!("part-{:05}.sql{enc}", i + 1) || p.bytes > MAX_PART {
                return Err(self.corrupt(
                    key!("cli.restore.site_reason_part_name"),
                    &[("part", printable(&p.name)), ("bytes", p.bytes.to_string())],
                ));
            }
        }
        let sum: u64 = m.parts.iter().map(|p| p.bytes).sum();
        if m.parts.is_empty() || sum != m.bytes {
            return Err(self.totals(sum, m.bytes));
        }
        Ok(m)
    }

    fn totals(&self, got: u64, want: u64) -> Failure {
        self.corrupt(
            key!("cli.restore.site_reason_totals"),
            &[("got", got.to_string()), ("want", want.to_string())],
        )
    }

    /// Every part in order, each matching its size and SHA-256, opened with `key` when sealed.
    fn parts(
        &self,
        site: &Site,
        m: &Manifest,
        secret: Option<&SecretKey>,
    ) -> Result<Vec<u8>, Failure> {
        // Grown part by part, each already checked: the manifest's own total is not trusted.
        let mut all = Vec::new();
        for p in &m.parts {
            let key = format!("{PREFIX}{}/{}", self.id, p.name);
            let body = get(self.run, site, &key, MAX_PART)?.ok_or_else(|| {
                self.corrupt(
                    key!("cli.restore.site_reason_part_missing"),
                    &[("part", p.name.clone())],
                )
            })?;
            let sha = hex(&sha256(&body));
            if body.len() as u64 != p.bytes || !sha.eq_ignore_ascii_case(&p.sha256) {
                return Err(self.corrupt(
                    key!("cli.restore.site_reason_part_mismatch"),
                    &[
                        ("part", p.name.clone()),
                        ("got", body.len().to_string()),
                        ("sha", sha.chars().take(12).collect()),
                        ("want", p.bytes.to_string()),
                        (
                            "want_sha",
                            printable(&p.sha256.chars().take(12).collect::<String>()),
                        ),
                    ],
                ));
            }
            match secret {
                Some(k) => all.extend(sealed::open_part(self.run.cx.text, k, &key, &body)?),
                None => all.extend_from_slice(&body),
            }
        }
        Ok(all)
    }

    /// The file's own row counts and AUTOINCREMENT marks are the manifest's.
    fn rows(&self, all: &[u8], m: &Manifest) -> Result<(), Failure> {
        let text = String::from_utf8_lossy(all);
        let counts: BTreeMap<String, u64> = crate::dump::counts(&text)
            .unwrap_or_default()
            .into_iter()
            .collect();
        let marks: BTreeMap<String, i64> = crate::dump::sequence_marks(&text).into_iter().collect();
        // A table the manifest leaves out wrote no rows.
        let n = |map: &BTreeMap<String, u64>, t: &str| map.get(t).copied().unwrap_or(0);
        let tables: BTreeSet<&String> = counts.keys().chain(m.rows.keys()).collect();
        let mut wrong: Vec<String> = tables
            .into_iter()
            .filter(|t| n(&counts, t) != n(&m.rows, t))
            .map(|t| format!("{t} {} / {}", n(&counts, t), n(&m.rows, t)))
            .collect();
        let s = |map: &BTreeMap<String, i64>, t: &str| map.get(t).copied().unwrap_or(0);
        let seqs: BTreeSet<&String> = marks.keys().chain(m.sequences.keys()).collect();
        wrong.extend(
            seqs.into_iter()
                .filter(|t| s(&marks, t) != s(&m.sequences, t))
                .map(|t| {
                    format!(
                        "sqlite_sequence {t} {} / {}",
                        s(&marks, t),
                        s(&m.sequences, t)
                    )
                }),
        );
        if wrong.is_empty() {
            return Ok(());
        }
        Err(self.corrupt(
            key!("cli.restore.site_reason_rows"),
            &[("tables", printable(&wrong.join(", ")))],
        ))
    }
}

/// Saves the checked dump as `backups/<run>-<database>.sql`; a file already there with the
/// same bytes (a run of the same command without `--yes`) is used as it is, any other is
/// never overwritten.
fn save(run: &mut Run, site: &Site, id: &str, all: &[u8]) -> Result<PathBuf, Failure> {
    let rel = format!("{}/{id}-{}.sql", folder(None), site.db_name);
    let path = run.cx.dir.join(&rel);
    let text = run.cx.text;
    let unwritable = |reason: String| {
        Failure::new(
            Code::RestoreSiteBackupUnwritable,
            text,
            key!("cli.error.restore_site_backup_unwritable"),
            &[("path", rel.clone()), ("reason", reason)],
        )
    };
    match std::fs::read(&path) {
        Ok(old) if old == all => {
            run.line(
                key!("cli.restore.site_backup_kept"),
                &[("file", rel.clone())],
            );
            return Ok(PathBuf::from(rel));
        }
        Ok(_) => {
            return Err(unwritable(
                text.t(key!("cli.backup.reason_file_exists"), &[]),
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(unwritable(e.to_string())),
    }
    write_atomic(&path, all).map_err(|e| unwritable(e.to_string()))?;
    run.line(
        key!("cli.restore.site_backup_saved"),
        &[("file", rel.clone())],
    );
    Ok(PathBuf::from(rel))
}

/// Step 1 for a file given: read before any call. `None` for a site backup, read once fetched.
pub(super) fn local(cx: &Context, opts: &Options) -> Result<Option<(Vec<u8>, Dump)>, Failure> {
    if opts.from_site_backup.is_some() {
        return Ok(None);
    }
    read_file(cx, opts, &opts.file.display().to_string()).map(Some)
}

/// The options the restore runs with (`file` the downloaded dump for a site backup), the file
/// as shown, its bytes and what it says.
pub(super) fn file(
    run: &mut Run,
    site: &Site,
    opts: &Options,
    local: Option<(Vec<u8>, Dump)>,
) -> Result<(Options, String, Vec<u8>, Dump), Failure> {
    let (opts, opened) = fetch(run, site, opts)?.unwrap_or_else(|| (opts.clone(), None));
    let shown = opts.file.display().to_string();
    let (bytes, dump) = match (local, opened) {
        (Some(l), _) => l,
        (None, Some(b)) => checked(run.cx, &shown, b)?,
        (None, None) => read_file(run.cx, &opts, &shown)?,
    };
    Ok((opts, shown, bytes, dump))
}

/// The options to restore with, and a sealed run's plaintext (held in memory only).
type Fetched = (Options, Option<Vec<u8>>);

/// The options with `file` set to the downloaded and checked dump, or `None` when the owner
/// gave a file. A sealed run's plaintext comes back too, its `file` only a name (for its date).
///
/// # Errors
/// `restore.site_backup_missing` (no finished run, or not the one named),
/// `restore.site_backup_corrupt` (a part or a total differs from the manifest),
/// `restore.site_backup_unwritable`, or the R2 call's own error. Nothing is changed on the site.
fn fetch(run: &mut Run, site: &Site, opts: &Options) -> Result<Option<Fetched>, Failure> {
    let Some(wanted) = &opts.from_site_backup else {
        return Ok(None);
    };
    let (id, m, all) = download(run, site, wanted, opts)?;
    let (file, opened) = if m.encrypted {
        let fp = ("fingerprint", m.recipient.clone());
        run.line(
            key!("cli.restore.site_backup_sealed"),
            &[("run", id.clone()), fp],
        );
        (
            PathBuf::from(format!("{id}-{}.sql.enc", site.db_name)),
            Some(all),
        )
    } else {
        (save(run, site, &id, &all)?, None)
    };
    let opts = Options {
        file,
        from_site_backup: None,
        ..opts.clone()
    };
    Ok(Some((opts, opened)))
}

/// The run asked for (`""`: the newest finished one), read from R2 and checked as above:
/// its id, manifest and the whole dump (a sealed run opened in memory with the owner's key
/// from `opts`). Writes nothing, here or on the site; `blog backup check` uses it as it is.
///
/// # Errors
/// As [`fetch`], minus the save; `restore.key_needed` / `restore.wrong_key` for a sealed run.
pub(crate) fn download(
    run: &mut Run,
    site: &Site,
    wanted: &str,
    opts: &Options,
) -> Result<(String, Manifest, Vec<u8>), Failure> {
    let id = pick(run, site, wanted)?;
    let check = Check { run, id: &id };
    let m = check.manifest(site)?;
    run.line(
        key!("cli.restore.site_backup_fetching"),
        &[
            ("run", id.clone()),
            ("parts", m.parts.len().to_string()),
            ("bytes", m.bytes.to_string()),
        ],
    );
    let key = sealed_key(run, opts, &id, &m)?;
    let check = Check { run, id: &id };
    let all = check.parts(site, &m, key.as_ref())?;
    // Sealed, the manifest's total counts ciphertext: each part's size and hash were checked.
    if !m.encrypted && all.len() as u64 != m.bytes {
        return Err(check.totals(all.len() as u64, m.bytes));
    }
    check.rows(&all, &m)?;
    Ok((id, m, all))
}

/// The owner's key for a sealed run (`None` for a plain one): given, and the one it was made for.
fn sealed_key(
    run: &Run,
    opts: &Options,
    id: &str,
    m: &Manifest,
) -> Result<Option<SecretKey>, Failure> {
    if !m.encrypted {
        return Ok(None);
    }
    let k = sealed::needed(run.cx, opts, &format!("{PREFIX}{id}/"))?;
    let got = k.public().fingerprint();
    if !got.eq_ignore_ascii_case(&m.recipient) {
        let args = [
            ("run", id.to_string()),
            ("want", printable(&m.recipient)),
            ("got", got),
        ];
        let msg = key!("cli.error.restore_site_backup_wrong_key");
        return Err(Failure::new(Code::RestoreWrongKey, run.cx.text, msg, &args));
    }
    Ok(Some(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_ids_are_the_plugins_utc_stamps() {
        assert!(is_run("20261206T030000Z"));
        for bad in [
            "2026120T030000Z",
            "20261206T030000",
            "../../x/030000Z",
            "20261206t030000Z",
        ] {
            assert!(!is_run(bad), "{bad}");
        }
    }

    #[test]
    fn only_a_trailing_cleanup_of_deletes_counts_as_reconciled() {
        let end = "-- rows \"t\" 1\n-- end of plumblog dump\n";
        let ok = format!(
            "INSERT INTO \"t\"(\"a\") VALUES(1);{RECONCILE}DELETE FROM \"c\" WHERE \"p\" IS NOT \
             NULL AND \"p\" NOT IN (SELECT \"id\" FROM \"t\");\n{end}"
        );
        assert_eq!(reconciled(&ok), ["c"]);
        // As the job writes it: indexes and triggers after the cleanup.
        let schema = ok.replace(
            &format!("\n{end}"),
            &format!(
                "\nCREATE INDEX i ON c (p);\nCREATE TRIGGER g AFTER INSERT ON t BEGIN DELETE \
                 FROM c WHERE p = 'x'; END;\n{end}"
            ),
        );
        assert_eq!(reconciled(&schema), ["c"]);
        let late = format!("{schema}DELETE FROM \"d\" WHERE 1;\n");
        assert!(reconciled(&late.replace(end, "")).is_empty());
        assert!(reconciled(&format!("x;{RECONCILE}{end}")).is_empty());
        assert!(reconciled(&format!("INSERT INTO t VALUES(1);\n{end}")).is_empty());
        // The marker line inside a post's text: what follows is not only deletes.
        let in_text = format!(
            "INSERT INTO \"posts\"(\"markdown\") VALUES('a{RECONCILE}b');\nCREATE INDEX i ON \
             posts (a);\n{end}"
        );
        assert!(reconciled(&in_text).is_empty());
        let quoted = format!("x;{RECONCILE}DELETE FROM t WHERE a = 'x';\n{end}");
        assert!(reconciled(&quoted).is_empty());
    }
}
