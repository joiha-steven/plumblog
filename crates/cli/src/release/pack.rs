//! `blog-release pack`: the update pack (`plumblog_release::pack`) from a bundle folder, as
//! `scripts/build-bundle` makes it. The files are read back and checked after writing, so a
//! bad pack fails the release build instead of an owner's update.

use super::Version;
use super::reason::Reason;
use crate::bundle;
use crate::setup::Failure;
use crate::text::{Code, Text};
use plumblog_i18n::key;
use plumblog_release::pack::{self, Index, PackError, Parts};
use std::fs;
use std::path::{Path, PathBuf};

/// What `pack` wrote.
#[derive(Debug)]
pub struct Packed {
    pub index_path: PathBuf,
    pub blob_path: PathBuf,
    pub index: Index,
}

fn file_failed(text: &Text, path: &Path, reason: String) -> Failure {
    Failure::new(
        Code::ReleaseFileFailed,
        text,
        key!("cli.release_tool.file_failed"),
        &[("path", path.display().to_string()), ("reason", reason)],
    )
}

/// `verify.pack_invalid` for `file`.
#[must_use]
pub fn pack_failure(text: &Text, file: &str, e: &PackError) -> Failure {
    Failure::new(
        Code::VerifyPackInvalid,
        text,
        key!("cli.error.verify_pack_invalid"),
        &[
            ("file", file.into()),
            ("at", e.at.chars().filter(|c| !c.is_control()).collect()),
            ("reason", Reason::Pack(e.problem.clone()).render(text)),
        ],
    )
}

/// The release commit: `commit` if given, else `git rev-parse HEAD` in the current folder.
fn commit_of(commit: Option<&str>, text: &Text) -> Result<String, Failure> {
    let c = if let Some(c) = commit {
        c.to_string()
    } else {
        let out = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .output()
            .map_err(|e| file_failed(text, Path::new("git"), e.to_string()))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(file_failed(text, Path::new("git rev-parse HEAD"), err));
        }
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    if plumblog_release::is_lower_hex(&c, 40) {
        Ok(c)
    } else {
        Err(Failure::new(
            Code::ArgsInvalid,
            text,
            key!("cli.release_tool.commit_invalid"),
            &[(
                "value",
                c.chars().filter(|c| !c.is_control()).take(60).collect(),
            )],
        ))
    }
}

/// Builds `plumblog-update-vX.Y.Z.{blob,json}` (X.Y.Z = this workspace's version) from the
/// bundle folder `dir` into `out`, then reads both back and verifies them.
///
/// # Errors
/// The bundle cannot be read, the files cannot be written, or the pack does not verify.
pub fn pack(dir: &Path, out: &Path, commit: Option<&str>, text: &Text) -> Result<Packed, Failure> {
    let commit = commit_of(commit, text)?;
    let b = bundle::load(dir).map_err(|e| file_failed(text, Path::new(&e.path), e.reason))?;
    let mut assets = Vec::with_capacity(b.assets.len());
    for a in &b.assets {
        let bytes = fs::read(&a.file).map_err(|e| file_failed(text, &a.file, e.to_string()))?;
        assets.push((a.path.clone(), bundle::content_type(&a.path).into(), bytes));
    }
    let version = Version::current();
    let (index, blob) = pack::build(Parts {
        version: version.to_string(),
        commit,
        compatibility_date: crate::deploy::COMPATIBILITY_DATE.into(),
        main_module: b.main_module,
        modules: b
            .modules
            .into_iter()
            .map(|m| (m.name, m.content_type.into(), m.bytes))
            .collect(),
        migrations: b
            .migrations
            .into_iter()
            .map(|m| (m.name, m.sql.into_bytes()))
            .collect(),
        headers: b.headers,
        assets,
    });
    let index_name = pack::index_name(version);
    index
        .validate()
        .map_err(|e| pack_failure(text, &index_name, &e))?;
    fs::create_dir_all(out).map_err(|e| file_failed(text, out, e.to_string()))?;
    let blob_path = out.join(&index.blob.name);
    let index_path = out.join(&index_name);
    fs::write(&blob_path, &blob).map_err(|e| file_failed(text, &blob_path, e.to_string()))?;
    fs::write(&index_path, index.to_bytes())
        .map_err(|e| file_failed(text, &index_path, e.to_string()))?;
    // What an updater will read: the files on disk, not the values in memory.
    let read = |p: &Path| fs::read(p).map_err(|e| file_failed(text, p, e.to_string()));
    let reread =
        Index::parse(&read(&index_path)?).map_err(|e| pack_failure(text, &index_name, &e))?;
    reread
        .verify_blob(&read(&blob_path)?)
        .map_err(|e| pack_failure(text, &index_name, &e))?;
    if reread != index {
        return Err(file_failed(
            text,
            &index_path,
            Reason::HashDiffers.render(text),
        ));
    }
    Ok(Packed {
        index_path,
        blob_path,
        index,
    })
}

/// Checks a written pack against the release bundle archive `gz`, as `blog update --verify`
/// does after signing: run on every dry run too, so a pack that differs from the bundle fails
/// the bundle job instead of the signed release.
///
/// # Errors
/// The archive cannot be read or unpacked, or the pack differs from it.
pub fn check_bundle(p: &Packed, gz: &Path, text: &Text) -> Result<(), Failure> {
    let read = |path: &Path| fs::read(path).map_err(|e| file_failed(text, path, e.to_string()));
    let files = super::unpack_bundle(&read(gz)?, p.index.version(), text)?;
    let index_name = pack::index_name(p.index.version());
    super::same_bundle::same_as_bundle(&p.index, &read(&p.blob_path)?, &files)
        .map_err(|(at, why)| super::same_bundle::pack_bundle_failure(text, &index_name, &at, &why))
}
