//! Installed packages in a backup (issue #456; docs/ARCHITECTURE.md, Theme and plugin
//! packages). Their D1 side (the `packages` rows, `site.theme_package`) travels in the database
//! dump like any table. Their R2 side is every object under `packages/`
//! (`plumblog_model::package_store`): `blog backup` lists the prefix page by page and copies each
//! object to `<dir>/packages/<key below the prefix>` with its own manifest, and `blog restore
//! --media --yes` puts each back, skipping a key the bucket already has (blobs are named by
//! their hash, and a document by its hash, so an existing key holds the same bytes).
//!
//! Neither fails for what the D1 rows name but no object holds: the Worker renders the bundled
//! theme then (`theme.package_invalid`), so it is one warning line naming what is missing.

use crate::backup::{
    HashSink, MANIFEST, Manifest, hash_file, problem, safe_key, stops_run, write_atomic,
};
use crate::cloudflare::{ApiError, Call, Client, Endpoint, ObjectError};
use crate::d1::Database;
use crate::deploy::Site;
use crate::setup::{Failure, Run};
use crate::text::{Code, Text};
use plumblog_auth::{base64url::hex, sha256::Sha256};
use plumblog_i18n::{Key, key};
use plumblog_model::package_store::{MAX_FILE, PREFIX, PackageKind, ThemeRef, blob_key, is_sha256};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Keys per list page: R2's most.
const LIST_PAGE: u32 = 1000;
/// Missing objects named one by one in the warning; the count covers the rest.
const SHOWN: usize = 20;

/// The backup folder's `packages/`.
fn root(run: &Run, dir: &str) -> PathBuf {
    run.cx.dir.join(dir).join("packages")
}

/// Whether the backup folder `dir` holds a package step's manifest.
pub(crate) fn in_backup(dir: &Path) -> bool {
    dir.join("packages").join(MANIFEST).is_file()
}

/// Whether the backup's copy of `name` (the key below [`PREFIX`]) is what its manifest entry
/// records, and a blob's bytes hash to its own name. `Err` is the reason, in words.
fn verified(text: &Text, manifest: &Manifest, root: &Path, name: &str) -> Result<u64, String> {
    let entry = manifest
        .objects
        .get(name)
        .ok_or_else(|| text.t(key!("cli.restore.corrupt_unrecorded"), &[]))?;
    let (len, sha) = hash_file(&root.join(name)).map_err(|e| {
        text.t(
            key!("cli.restore.corrupt_unreadable"),
            &[("reason", e.to_string())],
        )
    })?;
    if len != entry.bytes || sha != entry.sha256 {
        let short = |s: &str| s.chars().take(12).collect::<String>();
        return Err(text.t(
            key!("cli.restore.corrupt_manifest"),
            &[
                ("got", len.to_string()),
                ("sha", short(&sha)),
                ("want", entry.bytes.to_string()),
                ("want_sha", short(&entry.sha256)),
            ],
        ));
    }
    blob_ok(text, name, &sha)?;
    Ok(len)
}

/// A blob's bytes must hash to its name.
fn blob_ok(text: &Text, name: &str, sha: &str) -> Result<(), String> {
    match name.strip_prefix("blobs/") {
        Some(want) if want != sha => Err(text.t(
            key!("cli.backup_packages.reason_name"),
            &[("sha", sha.to_owned())],
        )),
        _ => Ok(()),
    }
}

fn list(run: &Run, site: &Site) -> Result<Vec<String>, ApiError> {
    let call = Call::new(Endpoint::R2ObjectList)
        .param("bucket_name", site.bucket.clone())
        .query("prefix", PREFIX);
    Ok(run
        .client
        .call_all(&call, LIST_PAGE, None)?
        .iter()
        .filter_map(|o| o.get("key").and_then(Value::as_str))
        .filter(|k| k.starts_with(PREFIX))
        .map(str::to_owned)
        .collect())
}

fn object(site: &Site, endpoint: Endpoint, key: &str) -> Call {
    Call::new(endpoint)
        .param("bucket_name", site.bucket.clone())
        .param("object_key", key)
}

/// The bytes of R2's object `key` (`None` if absent). Package files are capped at [`MAX_FILE`],
/// so one is held in memory.
fn get(client: &Client, site: &Site, key: &str) -> Result<Option<Vec<u8>>, ApiError> {
    let call = object(site, Endpoint::R2ObjectGet, key);
    let got = client
        .get_object_into(&call, MAX_FILE + 1, &|| Ok(Vec::new()))
        .map_err(ObjectError::api)?;
    Ok(got.map(|(b, _)| b))
}

/// The manifest, or an empty one (a first run, or a backup made before packages).
fn load_manifest(root: &Path) -> Manifest {
    fs::read_to_string(root.join(MANIFEST))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[derive(Default)]
struct Counts {
    copied: u64,
    kept: u64,
    bytes: u64,
    failed: u64,
}

/// [`backup`] unless the media step already stopped the run (`stopped`).
pub(crate) fn after(
    stopped: Option<Failure>,
    run: &mut Run,
    site: &Site,
    db: &Database,
    dir: &str,
) -> Option<Failure> {
    stopped.or_else(|| backup(run, site, db, dir))
}

/// `blog backup`'s package step, after the media. `None` when it finished; the failure
/// otherwise (the lines above name each object), so the backup is recorded as incomplete.
pub(crate) fn backup(run: &mut Run, site: &Site, db: &Database, dir: &str) -> Option<Failure> {
    let root = root(run, dir);
    run.line(key!("cli.backup_packages.start"), &[]);
    let keys = match list(run, site) {
        Ok(k) => k,
        Err(e) => return Some(run.api(&e)),
    };
    let mut manifest = load_manifest(&root);
    let mut n = Counts::default();
    for key in &keys {
        if let Err(f) = copy_one(run, site, &root, &mut manifest, key, &mut n) {
            return Some(f);
        }
    }
    let have = |k: &str| {
        k.strip_prefix(PREFIX)
            .is_some_and(|name| manifest.objects.contains_key(name))
    };
    let read = |k: &str| {
        let name = k.strip_prefix(PREFIX)?;
        fs::read(root.join(name)).ok()
    };
    report_refs(
        run,
        refs(db),
        &have,
        &read,
        key!("cli.backup_packages.missing"),
    );
    run.line(
        key!("cli.backup_packages.done"),
        &[
            ("objects", (n.copied + n.kept).to_string()),
            ("bytes", n.bytes.to_string()),
            ("copied", n.copied.to_string()),
            ("kept", n.kept.to_string()),
        ],
    );
    (n.failed > 0).then(|| {
        Failure::new(
            Code::BackupIncomplete,
            run.cx.text,
            key!("cli.backup_packages.incomplete"),
            &[("failed", n.failed.to_string())],
        )
    })
}

/// One listed object into the backup. `Err` only for what stops the run (a bad token, a disk
/// that cannot be written).
fn copy_one(
    run: &mut Run,
    site: &Site,
    root: &Path,
    manifest: &mut Manifest,
    key: &str,
    n: &mut Counts,
) -> Result<(), Failure> {
    let shown = crate::setup::printable(key);
    let Some(name) = key.strip_prefix(PREFIX).filter(|k| safe_key(k)) else {
        n.failed += 1;
        problem(
            run,
            Code::BackupKeyUnsafe,
            key!("cli.error.backup_key_unsafe"),
            &[("key", shown)],
        );
        return Ok(());
    };
    if let Ok(bytes) = verified(run.cx.text, manifest, root, name) {
        n.kept += 1;
        n.bytes += bytes;
        return Ok(());
    }
    let body = match get(run.client, site, key) {
        Ok(Some(b)) => b,
        // Listed, then gone: nothing to copy, and the reference check names it if it matters.
        Ok(None) => return Ok(()),
        Err(e) if stops_run(&e) => return Err(run.api(&e)),
        Err(e) => {
            n.failed += 1;
            let reason = run.api(&e).message;
            problem(
                run,
                Code::BackupObjectFailed,
                key!("cli.error.backup_object_failed"),
                &[("key", shown), ("reason", reason)],
            );
            return Ok(());
        }
    };
    if body.len() as u64 > MAX_FILE {
        n.failed += 1;
        let limit = MAX_FILE.to_string();
        problem(
            run,
            Code::BackupObjectTooBig,
            key!("cli.error.backup_object_too_big"),
            &[("key", shown), ("limit", limit)],
        );
        return Ok(());
    }
    let mut sha = Sha256::new();
    sha.update(&body);
    let sha = hex(&sha.finalize());
    if let Err(reason) = blob_ok(run.cx.text, name, &sha) {
        n.failed += 1;
        problem(
            run,
            Code::BackupChecksumMismatch,
            key!("cli.backup_packages.blob_mismatch"),
            &[("key", shown), ("reason", reason)],
        );
        return Ok(());
    }
    let path = root.join(name);
    let unwritable = |run: &Run, path: &Path, e: &std::io::Error| {
        Failure::new(
            Code::BackupMediaUnwritable,
            run.cx.text,
            key!("cli.error.backup_media_unwritable"),
            &[
                ("path", path.display().to_string()),
                ("reason", e.to_string()),
            ],
        )
    };
    write_atomic(&path, &body).map_err(|e| unwritable(run, &path, &e))?;
    let bytes = body.len() as u64;
    manifest
        .objects
        .insert(name.to_owned(), crate::backup::Entry { bytes, sha256: sha });
    let text = serde_json::to_string_pretty(&*manifest).unwrap_or_default();
    let mpath = root.join(MANIFEST);
    write_atomic(&mpath, text.as_bytes()).map_err(|e| unwritable(run, &mpath, &e))?;
    n.copied += 1;
    n.bytes += bytes;
    Ok(())
}

/// What `blog restore --media` adds to its totals: failures, and those a re-run can fix.
#[derive(Default)]
pub(crate) struct Restored {
    pub(crate) failed: u64,
    pub(crate) retry: u64,
}

/// `blog restore --media`'s package step, after the media. Without `yes` only the local check
/// runs and R2 is not called. `Err` only for what stops the run (a bad token).
pub(crate) fn restore(
    run: &mut Run,
    site: &Site,
    db: &Database,
    dir: &str,
    yes: bool,
) -> Result<Restored, Failure> {
    let root = root(run, dir);
    let manifest = load_manifest(&root);
    let mut out = Restored::default();
    if !yes {
        let (mut ready, mut bytes) = (0u64, 0u64);
        for name in manifest.objects.keys() {
            match verified(run.cx.text, &manifest, &root, name) {
                Ok(b) => (ready, bytes) = (ready + 1, bytes + b),
                Err(reason) => corrupt(run, &mut out, name, reason),
            }
        }
        let args = [("ready", ready.to_string()), ("bytes", bytes.to_string())];
        run.line(key!("cli.restore_packages.plan"), &args);
        return Ok(out);
    }
    let mut there: BTreeSet<String> = match list(run, site) {
        Ok(k) => k.into_iter().collect(),
        Err(e) if stops_run(&e) => return Err(run.api(&e)),
        Err(e) => {
            // Without the list nothing can be skipped safely; a re-run retries.
            let reason = run.api(&e).message;
            problem(
                run,
                Code::RestoreMediaFailed,
                key!("cli.error.restore_media_failed"),
                &[("key", PREFIX.to_owned()), ("reason", reason)],
            );
            return Ok(Restored {
                failed: 1,
                retry: 1,
            });
        }
    };
    let (mut put, mut skipped) = (0u64, 0u64);
    for name in manifest.objects.keys() {
        let key = format!("{PREFIX}{name}");
        if there.contains(&key) {
            skipped += 1;
            continue;
        }
        if let Err(reason) = verified(run.cx.text, &manifest, &root, name) {
            corrupt(run, &mut out, name, reason);
            continue;
        }
        if put_one(run, site, &root, name, &mut out)? {
            put += 1;
            there.insert(key);
        }
    }
    let client = run.client;
    let have = |k: &str| there.contains(k);
    let read = |k: &str| match k
        .strip_prefix(PREFIX)
        .filter(|n| manifest.objects.contains_key(*n))
    {
        Some(name) => fs::read(root.join(name)).ok(),
        None => get(client, site, k).ok().flatten(),
    };
    report_refs(
        run,
        refs(db),
        &have,
        &read,
        key!("cli.restore_packages.missing"),
    );
    let args = [
        ("put", put.to_string()),
        ("skipped", skipped.to_string()),
        ("failed", out.failed.to_string()),
    ];
    run.line(key!("cli.restore_packages.done"), &args);
    Ok(out)
}

fn corrupt(run: &mut Run, out: &mut Restored, name: &str, reason: String) {
    out.failed += 1;
    let shown = crate::setup::printable(&format!("{PREFIX}{name}"));
    problem(
        run,
        Code::RestoreMediaCorrupt,
        key!("cli.error.restore_media_corrupt"),
        &[("key", shown), ("reason", reason)],
    );
}

/// One PUT and a read-back. `Ok(false)` when it failed (counted and reported).
fn put_one(
    run: &mut Run,
    site: &Site,
    root: &Path,
    name: &str,
    out: &mut Restored,
) -> Result<bool, Failure> {
    let key = format!("{PREFIX}{name}");
    let shown = crate::setup::printable(&key);
    let path = root.join(name);
    // As the Worker stores them (crates/worker/src/api/v1/packages.rs).
    let mime = if name.starts_with("blobs/") {
        "application/octet-stream"
    } else {
        "application/json"
    };
    let call = object(site, Endpoint::R2ObjectPut, &key).raw_file(mime, path.clone());
    let failed = |run: &mut Run, out: &mut Restored, e: &ApiError| -> Result<bool, Failure> {
        if stops_run(e) {
            return Err(run.api(e));
        }
        out.failed += 1;
        out.retry += 1;
        let reason = run.api(e).message;
        problem(
            run,
            Code::RestoreMediaFailed,
            key!("cli.error.restore_media_failed"),
            &[("key", shown.clone()), ("reason", reason)],
        );
        Ok(false)
    };
    if let Err(e) = run.client.put_object(&call) {
        return failed(run, out, &e);
    }
    let back = run
        .client
        .get_object_into(
            &object(site, Endpoint::R2ObjectGet, &key),
            MAX_FILE + 1,
            &|| Ok(HashSink::default()),
        )
        .map_err(ObjectError::api)
        .map(|got| got.map(|(h, _)| hex(&h.sha.finalize())));
    let want = hash_file(&path).map(|(_, s)| s).unwrap_or_default();
    let detail = match back {
        Ok(Some(sha)) if sha == want => return Ok(true),
        Ok(Some(_)) => run.t(key!("cli.restore_packages.readback_other"), &[]),
        Ok(None) => run.t(key!("cli.restore.readback_absent"), &[]),
        Err(e) => return failed(run, out, &e),
    };
    out.failed += 1;
    problem(
        run,
        Code::RestoreMediaFailed,
        key!("cli.error.restore_media_verify_failed"),
        &[("key", shown.clone()), ("detail", detail)],
    );
    Ok(false)
}

/// Only what the reference check reads from a theme document.
#[derive(Deserialize)]
struct Doc {
    #[serde(default)]
    assets: BTreeMap<String, String>,
}

/// The document key of every installed theme version D1 names: the `packages` rows and the
/// active `site.theme_package`.
fn refs(db: &Database) -> Result<BTreeSet<String>, ApiError> {
    let mut docs = BTreeSet::new();
    let rows = db.rows(
        "SELECT id, version, hash FROM packages WHERE kind = 'theme'",
        &[],
    )?;
    for r in &rows {
        let s = |c: &str| {
            r.get(c)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        if let Some(t) = ThemeRef::new(PackageKind::Theme, &s("id"), &s("version"), &s("hash")) {
            docs.insert(t.doc_key());
        }
    }
    let site = db.rows("SELECT * FROM site LIMIT 1", &[])?;
    if let Some(t) = site
        .first()
        .and_then(|r| r.get("theme_package"))
        .and_then(Value::as_str)
        .and_then(|v| ThemeRef::parse(PackageKind::Theme, v))
    {
        docs.insert(t.doc_key());
    }
    Ok(docs)
}

/// Every document D1 names and every blob such a document lists that `have` lacks, as one
/// warning line (`warn`, with `{count}` and `{list}`). Never fails the command.
fn report_refs(
    run: &mut Run,
    refs: Result<BTreeSet<String>, ApiError>,
    have: &dyn Fn(&str) -> bool,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    warn: Key,
) {
    let docs = match refs {
        Ok(d) => d,
        Err(e) => {
            let error = e.message(run.cx.text);
            run.line(key!("cli.backup_packages.refs_unread"), &[("error", error)]);
            return;
        }
    };
    let mut missing: Vec<String> = Vec::new();
    for doc in &docs {
        if !have(doc) {
            missing.push(doc.clone());
            continue;
        }
        let parsed = read(doc).and_then(|b| serde_json::from_slice::<Doc>(&b).ok());
        let Some(parsed) = parsed else {
            missing.push(doc.clone());
            continue;
        };
        let blobs: BTreeSet<&String> = parsed.assets.values().collect();
        for sha in blobs {
            let k = if is_sha256(sha) {
                blob_key(sha)
            } else {
                format!("{PREFIX}blobs/{sha}")
            };
            if !have(&k) {
                missing.push(k);
            }
        }
    }
    if missing.is_empty() {
        return;
    }
    let count = missing.len().to_string();
    let list = missing
        .iter()
        .take(SHOWN)
        .map(|k| crate::setup::printable(k))
        .collect::<Vec<_>>()
        .join(", ");
    run.line(warn, &[("count", count), ("list", list)]);
}
