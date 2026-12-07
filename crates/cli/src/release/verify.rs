//! `blog update --verify <dir>`: checks a downloaded release folder offline, the way the
//! admin updater will trust it: `SHA256SUMS` signed by the built-in key, every file in the
//! folder listed with its SHA-256 and nothing else there, and the update pack consistent with
//! itself and with the release bundle.

use super::minisign::{KeyError, PublicKey, SigError, key_id_hex, verify};
use super::pack::pack_failure;
use super::reason::Reason;
use super::{Version, sha256_hex, unpack_bundle};
use crate::setup::Failure;
use crate::text::{Code, Text};
use plumblog_i18n::{Key, key};
use plumblog_release::pack::{self, Index, PackError, Problem};
use plumblog_release::sums::Sums;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const SUMS: &str = "SHA256SUMS";
const SIG: &str = "SHA256SUMS.minisig";
/// Largest release file read; the biggest today is the 11 MB update blob.
const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// What `--verify` needs; `main` passes the built-in key, tests their own.
#[derive(Clone, Debug)]
pub struct Verify {
    /// The minisign public key file text.
    pub key: String,
    pub dir: PathBuf,
}

/// What a successful check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub version: Option<Version>,
    /// Files listed in `SHA256SUMS`, all checked.
    pub files: usize,
    /// `(assets, migrations)` of the update pack, if the release has one.
    pub pack: Option<(usize, usize)>,
}

fn fail(code: Code, text: &Text, k: Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, text, k, args)
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

fn read(path: &Path, text: &Text) -> Result<Vec<u8>, Failure> {
    let failed = |reason: String| {
        fail(
            Code::VerifyReadFailed,
            text,
            key!("cli.error.verify_read_failed"),
            &[("path", path.display().to_string()), ("reason", reason)],
        )
    };
    let meta = fs::symlink_metadata(path).map_err(|e| failed(e.to_string()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(failed(Reason::TooLarge.render(text)));
    }
    fs::read(path).map_err(|e| failed(e.to_string()))
}

/// The version in a release file name (`blog-vX.Y.Z-...`, `plumblog-bundle-vX.Y.Z.tar.gz`,
/// `plumblog-update-vX.Y.Z.json`): `Ok(None)` for other names, `Err(())` for a release name
/// whose version does not read (`blog-v0.1.2.3-...`), so no file escapes the version check.
fn version_in(name: &str) -> Result<Option<Version>, ()> {
    let Some(rest) = ["plumblog-update-v", "plumblog-bundle-v", "blog-v"]
        .iter()
        .find_map(|p| name.strip_prefix(p))
    else {
        return Ok(None);
    };
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    Version::parse(rest[..end].trim_end_matches('.'))
        .map(Some)
        .ok_or(())
}

/// The folder's entries other than the two signature files; anything that is not a plain
/// file (a folder, a link) is returned too, so it is refused as unlisted.
fn entries(dir: &Path, text: &Text) -> Result<Vec<(String, bool)>, Failure> {
    let failed = |e: std::io::Error| {
        fail(
            Code::VerifyReadFailed,
            text,
            key!("cli.error.verify_read_failed"),
            &[
                ("path", dir.display().to_string()),
                ("reason", e.to_string()),
            ],
        )
    };
    let mut out = Vec::new();
    for e in fs::read_dir(dir).map_err(failed)? {
        let e = e.map_err(failed)?;
        let name = e.file_name().to_string_lossy().into_owned();
        let plain = fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file());
        if (name == SUMS || name == SIG) && plain {
            continue;
        }
        out.push((name, plain));
    }
    out.sort();
    Ok(out)
}

/// The verified `SHA256SUMS` and its trusted comment.
fn signed_sums(key: &PublicKey, v: &Verify, text: &Text) -> Result<(Sums, String), Failure> {
    let dir = v.dir.display().to_string();
    let missing = |file: &str| {
        fail(
            Code::VerifyFileMissing,
            text,
            key!("cli.error.verify_file_missing"),
            &[("file", file.into()), ("dir", dir.clone())],
        )
    };
    let path = |f: &str| v.dir.join(f);
    if !path(SUMS).is_file() {
        return Err(missing(SUMS));
    }
    if !path(SIG).is_file() {
        return Err(missing(SIG));
    }
    let sums = read(&path(SUMS), text)?;
    let sig = read(&path(SIG), text)?;
    let invalid = |reason: Reason| {
        fail(
            Code::VerifySignatureInvalid,
            text,
            key!("cli.error.verify_signature_invalid"),
            &[
                ("file", SUMS.into()),
                ("dir", dir.clone()),
                ("reason", reason.render(text)),
            ],
        )
    };
    let sig = String::from_utf8(sig).map_err(|_| invalid(Reason::SignatureNotText))?;
    let comment = verify(key, &sig, &sums).map_err(|e| match e {
        SigError::KeyMismatch { want, got } => fail(
            Code::VerifyKeyMismatch,
            text,
            key!("cli.error.verify_key_mismatch"),
            &[("file", SUMS.into()), ("got", got), ("want", want)],
        ),
        SigError::Prehashed => invalid(Reason::SignaturePrehashed),
        SigError::Malformed(why) => invalid(why),
        SigError::Invalid => invalid(Reason::SignatureBad),
    })?;
    let sums = String::from_utf8(sums).map_err(|_| invalid(Reason::SumsNotText))?;
    let sums = Sums::parse(&sums).map_err(|e| {
        fail(
            Code::VerifySumsInvalid,
            text,
            key!("cli.error.verify_sums_invalid"),
            &[
                ("dir", dir.clone()),
                ("reason", Reason::Sums(e).render(text)),
            ],
        )
    })?;
    Ok((sums, comment))
}

type Listed = (Option<(Version, String)>, BTreeMap<String, Vec<u8>>);

/// The release version found in file names (with the first file naming it), and the pack
/// and bundle bytes: every listed file is present and has its signed hash.
fn listed_files(
    v: &Verify,
    sums: &Sums,
    on_disk: &[(String, bool)],
    dir: &str,
    text: &Text,
) -> Result<Listed, Failure> {
    let mut version: Option<(Version, String)> = None;
    let mut kept: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (name, want) in sums.iter() {
        if !on_disk.iter().any(|(n, _)| n == name) {
            return Err(fail(
                Code::VerifyFileMissing,
                text,
                key!("cli.error.verify_file_missing"),
                &[("file", name.into()), ("dir", dir.into())],
            ));
        }
        let bytes = read(&v.dir.join(name), text)?;
        let got = sha256_hex(&bytes);
        if got != want {
            return Err(fail(
                Code::VerifyHashMismatch,
                text,
                key!("cli.error.verify_hash_mismatch"),
                &[("file", name.into()), ("got", got), ("want", want.into())],
            ));
        }
        let fv = version_in(name).map_err(|()| {
            fail(
                Code::VerifyVersionMismatch,
                text,
                key!("cli.error.verify_version_unreadable"),
                &[("file", name.into())],
            )
        })?;
        if let Some(fv) = fv {
            match &version {
                Some((w, first)) if *w != fv => {
                    return Err(version_mismatch(text, name, fv, *w, first));
                }
                Some(_) => {}
                None => version = Some((fv, name.to_string())),
            }
        }
        if name.starts_with("plumblog-update-v") || name.starts_with("plumblog-bundle-v") {
            kept.insert(name.into(), bytes);
        }
    }
    Ok((version, kept))
}

/// `blog update --verify`.
///
/// # Errors
/// [`Failure`] with a `verify.*`, `update.*` or `release.*` code, naming the first problem.
pub fn run(v: &Verify, text: &Text, out: &mut dyn Write) -> Result<Summary, Failure> {
    let key = PublicKey::parse(&v.key).map_err(|e| match e {
        KeyError::Placeholder => fail(
            Code::VerifyNoKey,
            text,
            key!("cli.error.verify_no_key"),
            &[("page", super::fetch::RELEASES_PAGE.into())],
        ),
        KeyError::Malformed(why) => fail(
            Code::Internal,
            text,
            key!("cli.error.internal"),
            &[("detail", format!("embedded release key: {why}"))],
        ),
    })?;
    let on_disk = entries(&v.dir, text)?;
    let (sums, comment) = signed_sums(&key, v, text)?;
    let dir = v.dir.display().to_string();
    let _ = writeln!(
        out,
        "{}",
        text.t(
            key!("cli.update.signature_ok"),
            &[("file", SUMS.into()), ("key_id", key_id_hex(&key.key_id))],
        )
    );
    if let Some((name, _)) = on_disk
        .iter()
        .find(|(n, plain)| !plain || sums.get(n).is_none())
    {
        return Err(fail(
            Code::VerifyFileUnlisted,
            text,
            key!("cli.error.verify_file_unlisted"),
            &[("file", clean(name)), ("dir", dir)],
        ));
    }
    let (version, kept) = listed_files(v, &sums, &on_disk, &dir, text)?;
    // A signed list naming no release file proves nothing about a release: refuse it.
    let Some((ver, first)) = version else {
        return Err(fail(
            Code::VerifyFileMissing,
            text,
            key!("cli.error.verify_file_missing"),
            &[
                ("file", "plumblog-bundle-vX.Y.Z.tar.gz".into()),
                ("dir", dir),
            ],
        ));
    };
    check_comment_version(&comment, ver, &first, text)?;
    let pack = check_pack(ver, &sums, &kept, &dir, text)?;
    let version = Some(ver);
    let s = Summary {
        version,
        files: sums.len(),
        pack,
    };
    let mut args = vec![
        (
            "version",
            version.map_or_else(|| "-".into(), |v| v.to_string()),
        ),
        ("dir", v.dir.display().to_string()),
        ("files", s.files.to_string()),
    ];
    let k = match pack {
        Some((assets, migrations)) => {
            args.push(("assets", assets.to_string()));
            args.push(("migrations", migrations.to_string()));
            key!("cli.update.verified")
        }
        None => key!("cli.update.verified_no_pack"),
    };
    let _ = writeln!(out, "{}", text.t(k, &args));
    Ok(s)
}

/// `blog update --verify <dir>` as `main` runs it: the embedded key, output on stdout.
///
/// # Errors
/// The failure's code and message.
pub fn command(text: &Text, dir: PathBuf) -> Result<String, (Code, String)> {
    let v = Verify {
        key: super::PUBLIC_KEY.into(),
        dir,
    };
    run(&v, text, &mut std::io::stdout().lock()).map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// From the first release with the admin updater on, the trusted comment names the version,
/// so a signature cannot be replayed onto a folder renamed to another version.
fn check_comment_version(
    comment: &str,
    version: Version,
    first: &str,
    text: &Text,
) -> Result<(), Failure> {
    if Version::parse(pack::MIN_FROM).is_none_or(|min| version < min) {
        return Ok(());
    }
    let got = plumblog_release::minisign::trusted_field(comment, "version");
    match got.and_then(Version::parse) {
        Some(g) if g == version => Ok(()),
        Some(g) => Err(version_mismatch(text, SIG, g, version, first)),
        None => Err(fail(
            Code::VerifyVersionMismatch,
            text,
            key!("cli.error.verify_version_unreadable"),
            &[("file", SIG.into())],
        )),
    }
}

fn version_mismatch(text: &Text, file: &str, got: Version, want: Version, first: &str) -> Failure {
    fail(
        Code::VerifyVersionMismatch,
        text,
        key!("cli.error.verify_version_mismatch"),
        &[
            ("file", file.into()),
            ("got", got.to_string()),
            ("want", want.to_string()),
            ("first", first.into()),
        ],
    )
}

/// The update pack of `version`, if listed: valid, its blob listed with the index's hash,
/// every asset hash right, and equal to the release bundle when that is listed too.
fn check_pack(
    version: Version,
    sums: &Sums,
    kept: &BTreeMap<String, Vec<u8>>,
    dir: &str,
    text: &Text,
) -> Result<Option<(usize, usize)>, Failure> {
    let index_name = pack::index_name(version);
    let Some(raw) = kept.get(&index_name) else {
        // From the first release with the admin updater on, a release without its pack would
        // leave every site unable to update from the admin: refuse it.
        if Version::parse(pack::MIN_FROM).is_some_and(|min| version >= min) {
            return Err(fail(
                Code::VerifyFileMissing,
                text,
                key!("cli.error.verify_file_missing"),
                &[("file", index_name), ("dir", dir.into())],
            ));
        }
        return Ok(None);
    };
    let bad = |at: &str, problem: Problem| {
        pack_failure(
            text,
            &index_name,
            &PackError {
                at: at.into(),
                problem,
            },
        )
    };
    let index = Index::parse(raw).map_err(|e| pack_failure(text, &index_name, &e))?;
    if index.version() != version {
        return Err(version_mismatch(
            text,
            &index_name,
            index.version(),
            version,
            &index_name,
        ));
    }
    if sums.get(&index.blob.name) != Some(index.blob.sha256.as_str()) {
        return Err(bad("blob", Problem::BlobDiffers));
    }
    let blob = kept
        .get(&index.blob.name)
        .ok_or_else(|| bad("blob", Problem::BlobDiffers))?;
    index
        .verify_blob(blob)
        .map_err(|e| pack_failure(text, &index_name, &e))?;
    let bundle_name = format!("plumblog-bundle-{}.tar.gz", version.tag());
    if let Some(gz) = kept.get(&bundle_name) {
        let files = unpack_bundle(gz, version, text)?;
        super::same_bundle::same_as_bundle(&index, blob, &files).map_err(|(at, why)| {
            super::same_bundle::pack_bundle_failure(text, &index_name, &at, &why)
        })?;
    }
    Ok(Some((index.assets.files.len(), index.migrations.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_come_from_release_file_names() {
        let v = Ok(Some(Version(0, 1, 2)));
        assert_eq!(version_in("plumblog-update-v0.1.2.json"), v);
        assert_eq!(version_in("plumblog-update-v0.1.2.blob"), v);
        assert_eq!(version_in("plumblog-bundle-v0.1.2.tar.gz"), v);
        assert_eq!(version_in("blog-v0.1.2-x86_64-pc-windows-msvc.zip"), v);
        assert_eq!(version_in("LICENSE"), Ok(None));
        // A release name whose version does not read is an error, never skipped.
        assert_eq!(version_in("blog-vx.tar.gz"), Err(()));
        assert_eq!(version_in("blog-v0.1.2.3-x.tar.gz"), Err(()));
        assert_eq!(version_in("plumblog-bundle-v0.1.tar.gz"), Err(()));
    }

    #[test]
    fn the_trusted_comment_must_name_the_version_from_0_1_2() {
        let text = Text::new("en");
        let v = Version(0, 1, 2);
        let ok = plumblog_release::minisign::release_comment(1, SUMS, "0.1.2");
        assert!(check_comment_version(&ok, v, "x", &text).is_ok());
        let other = plumblog_release::minisign::release_comment(1, SUMS, "0.1.3");
        let f = check_comment_version(&other, v, "x", &text).unwrap_err();
        assert_eq!(f.code, Code::VerifyVersionMismatch);
        let none = check_comment_version("timestamp:1\tfile:SHA256SUMS", v, "x", &text);
        assert_eq!(none.unwrap_err().code, Code::VerifyVersionMismatch);
        // Releases before the admin updater were signed without it.
        assert!(check_comment_version("timestamp:1", Version(0, 1, 1), "x", &text).is_ok());
    }
}
