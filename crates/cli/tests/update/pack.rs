//! `blog-release pack` and `blog update --verify` on a fake release folder: a small bundle,
//! its update pack, the bundle archive and a signed `SHA256SUMS`, all in a temp dir.

use crate::TempDir;
use crate::deploy::make_bundle;
use crate::fake_release::{bundle_json, files_under, gzip, tar, tar_entry};
use plumblog_cli::release::Version;
use plumblog_cli::release::minisign::SecretKey;
use plumblog_cli::release::pack::{check_bundle as check_pack_bundle, pack};
use plumblog_cli::release::sha256_hex;
use plumblog_cli::release::verify::{Summary, Verify, run};
use plumblog_cli::setup::Failure;
use plumblog_cli::text::{Code, Text};
use plumblog_release::pack::{Index, blob_name, index_name};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn en() -> Text {
    Text::new("en")
}

fn version() -> Version {
    Version::current()
}

/// The bundle archive of `bundle`, as package-release makes it (with bundle.json).
fn bundle_archive(bundle: &Path) -> Vec<u8> {
    let mut files = files_under(bundle);
    let json = bundle_json(&version().to_string(), &files);
    files.push(("bundle.json".into(), json));
    let entries: Vec<Vec<u8>> = files
        .iter()
        .map(|(p, b)| tar_entry(p, b'0', "", b))
        .collect();
    gzip(&tar(&entries))
}

/// Writes `SHA256SUMS` for every file in `dir` and signs it with `key`.
fn sign(dir: &Path, key: &SecretKey) {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with("SHA256SUMS"))
        .collect();
    names.sort();
    let mut sums = String::new();
    for n in &names {
        let h = sha256_hex(&fs::read(dir.join(n)).unwrap());
        let _ = writeln!(sums, "{h}  {n}");
    }
    fs::write(dir.join("SHA256SUMS"), &sums).unwrap();
    fs::write(
        dir.join("SHA256SUMS.minisig"),
        key.sign(
            sums.as_bytes(),
            &plumblog_release::minisign::release_comment(1, "SHA256SUMS", &version().to_string()),
        ),
    )
    .unwrap();
}

struct Release {
    _tmp: TempDir,
    bundle: PathBuf,
    dir: PathBuf,
    key: SecretKey,
}

/// A complete, signed release folder.
fn release() -> Release {
    let tmp = TempDir::new();
    let bundle = make_bundle(&tmp);
    let dir = tmp.0.join("release");
    pack(&bundle, &dir, Some(COMMIT), &en()).unwrap();
    let tag = version().tag();
    fs::write(
        dir.join(format!("plumblog-bundle-{tag}.tar.gz")),
        bundle_archive(&bundle),
    )
    .unwrap();
    fs::write(
        dir.join(format!("blog-{tag}-x86_64-unknown-linux-musl.tar.gz")),
        b"not really a blog",
    )
    .unwrap();
    let key = SecretKey::generate().unwrap();
    sign(&dir, &key);
    Release {
        _tmp: tmp,
        bundle,
        dir,
        key,
    }
}

#[test]
fn pack_is_checked_against_the_bundle_archive_before_signing() {
    let tmp = TempDir::new();
    let bundle = make_bundle(&tmp);
    let p = pack(&bundle, &tmp.0.join("out"), Some(COMMIT), &en()).unwrap();
    let gz = tmp.0.join("bundle.tar.gz");
    fs::write(&gz, bundle_archive(&bundle)).unwrap();
    check_pack_bundle(&p, &gz, &en()).unwrap();
    // The archive gains a file the pack lacks: refused, naming it.
    fs::write(bundle.join("assets/extra.txt"), b"x").unwrap();
    fs::write(&gz, bundle_archive(&bundle)).unwrap();
    let f = check_pack_bundle(&p, &gz, &en()).unwrap_err();
    assert_eq!(f.code, Code::VerifyPackInvalid, "{}", f.message);
    assert!(f.message.contains("/extra.txt"), "{}", f.message);
}

fn check_with(r: &Release, key: &str, lang: &str) -> (Result<Summary, Failure>, String) {
    let v = Verify {
        key: key.into(),
        dir: r.dir.clone(),
    };
    let mut out = Vec::new();
    let res = run(&v, &Text::new(lang), &mut out);
    (res, String::from_utf8(out).unwrap())
}

fn check(r: &Release) -> (Result<Summary, Failure>, String) {
    check_with(r, &r.key.public().to_file(), "en")
}

fn failed(r: &(Result<Summary, Failure>, String), want: Code) -> String {
    match &r.0 {
        Ok(s) => panic!("expected {want:?}, got {s:?}\n{}", r.1),
        Err(f) => {
            assert_eq!(f.code, want, "{}", f.message);
            f.message.clone()
        }
    }
}

#[test]
fn pack_is_deterministic_and_reads_back() {
    let tmp = TempDir::new();
    let bundle = make_bundle(&tmp);
    let a = pack(&bundle, &tmp.0.join("a"), Some(COMMIT), &en()).unwrap();
    let b = pack(&bundle, &tmp.0.join("b"), Some(COMMIT), &en()).unwrap();
    for name in [blob_name(version()), index_name(version())] {
        assert_eq!(
            fs::read(tmp.0.join("a").join(&name)).unwrap(),
            fs::read(tmp.0.join("b").join(&name)).unwrap(),
            "{name}"
        );
    }
    assert_eq!(a.index, b.index);
    let index = Index::parse(&fs::read(&a.index_path).unwrap()).unwrap();
    index.verify_blob(&fs::read(&a.blob_path).unwrap()).unwrap();
    assert_eq!(index.commit, COMMIT);
    assert_eq!(index.version, version().to_string());
    assert_eq!(index.worker.main_module, "index.js");
    assert_eq!(
        index.worker.compatibility_date,
        plumblog_cli::deploy::COMPATIBILITY_DATE
    );
    // Top-level modules only, as `blog deploy` uploads them.
    let modules: Vec<_> = index
        .worker
        .modules
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(modules, ["index.js", "index_bg.wasm"]);
    assert_eq!(
        index.migrations.len(),
        plumblog_cli::migrations::bundled().len()
    );
    assert_eq!(
        index.assets.headers.as_deref(),
        Some("/admin/*\n  Cache-Control: no-cache\n")
    );
    assert!(index.assets.files.iter().all(|f| f.path != "/_headers"));
    // The same hashes `blog deploy` sends for the same files.
    let loaded = plumblog_cli::bundle::load(&bundle).unwrap();
    for asset in &loaded.assets {
        let f = index
            .assets
            .files
            .iter()
            .find(|f| f.path == asset.path)
            .unwrap();
        assert_eq!(f.hash, asset.hash, "{}", asset.path);
    }
    assert_eq!(index.assets.files.len(), loaded.assets.len());
}

#[test]
fn pack_refuses_a_bad_commit_or_bundle() {
    let tmp = TempDir::new();
    let bundle = make_bundle(&tmp);
    let e = pack(&bundle, &tmp.0.join("o"), Some("abc"), &en()).unwrap_err();
    assert_eq!(e.code, Code::ArgsInvalid);
    assert!(
        e.message.contains("\"abc\" is not a commit"),
        "{}",
        e.message
    );
    fs::remove_file(bundle.join("worker/index_bg.wasm")).unwrap();
    let e = pack(&bundle, &tmp.0.join("o"), Some(COMMIT), &en()).unwrap_err();
    assert_eq!(e.code, Code::ReleaseFileFailed);
    assert!(
        !tmp.0.join("o").exists(),
        "nothing written for a bad bundle"
    );
}

#[test]
fn a_complete_release_verifies() {
    let r = release();
    let (res, out) = check(&r);
    let s = res.unwrap();
    assert_eq!(s.version, Some(version()));
    assert_eq!(s.files, 4);
    let assets = plumblog_cli::bundle::load(&r.bundle).unwrap().assets.len();
    let migrations = plumblog_cli::migrations::bundled().len();
    assert_eq!(s.pack, Some((assets, migrations)));
    assert!(
        out.contains("SHA256SUMS is signed by the plumblog release key"),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "all 4 files match the signed SHA256SUMS, and the update pack ({assets} assets, {migrations} migrations)"
        )),
        "{out}"
    );
    // Without the pack: refused from the first release with the admin updater on (the admin
    // could not update to it); before that, the rest verifies and says there is none.
    for f in [blob_name(version()), index_name(version())] {
        fs::remove_file(r.dir.join(f)).unwrap();
    }
    sign(&r.dir, &r.key);
    let got = check(&r);
    let min = Version::parse(plumblog_release::pack::MIN_FROM).unwrap();
    if version() >= min {
        let msg = failed(&got, Code::VerifyFileMissing);
        assert!(msg.contains(&index_name(version())), "{msg}");
    } else {
        let (res, out) = got;
        assert_eq!(res.unwrap().pack, None);
        assert!(out.contains("It has no update pack."), "{out}");
    }
}

#[test]
fn one_bit_in_the_blob_is_refused() {
    let r = release();
    let blob = r.dir.join(blob_name(version()));
    let mut b = fs::read(&blob).unwrap();
    b[100] ^= 1;
    fs::write(&blob, &b).unwrap();
    let msg = failed(&check(&r), Code::VerifyHashMismatch);
    assert!(msg.contains(&blob_name(version())), "{msg}");
    // Even with SHA256SUMS signed over the changed blob, the index does not match it.
    sign(&r.dir, &r.key);
    let msg = failed(&check(&r), Code::VerifyPackInvalid);
    assert!(
        msg.contains("blob: the blob's size or SHA-256 differs"),
        "{msg}"
    );
}

#[test]
fn a_pack_that_differs_from_the_bundle_is_refused() {
    let r = release();
    // A pack built from a changed bundle, signed: valid alone, but not this release's bundle.
    fs::write(r.bundle.join("assets/robots.txt"), b"User-agent: *\n").unwrap();
    pack(&r.bundle, &r.dir, Some(COMMIT), &en()).unwrap();
    sign(&r.dir, &r.key);
    let msg = failed(&check(&r), Code::VerifyPackInvalid);
    assert!(
        msg.contains("asset /robots.txt: it is not in the release bundle, or differs from it"),
        "{msg}"
    );
}

#[test]
fn unlisted_and_missing_files_are_refused() {
    let r = release();
    fs::write(r.dir.join("extra.txt"), b"x").unwrap();
    let msg = failed(&check(&r), Code::VerifyFileUnlisted);
    assert!(msg.contains("extra.txt"), "{msg}");
    fs::remove_file(r.dir.join("extra.txt")).unwrap();
    fs::create_dir(r.dir.join("sub")).unwrap();
    failed(&check(&r), Code::VerifyFileUnlisted);
    fs::remove_dir(r.dir.join("sub")).unwrap();
    let bundle = format!("plumblog-bundle-{}.tar.gz", version().tag());
    fs::remove_file(r.dir.join(&bundle)).unwrap();
    let msg = failed(&check(&r), Code::VerifyFileMissing);
    assert!(msg.contains(&bundle), "{msg}");
    fs::remove_file(r.dir.join("SHA256SUMS.minisig")).unwrap();
    let msg = failed(&check(&r), Code::VerifyFileMissing);
    assert!(msg.contains("SHA256SUMS.minisig"), "{msg}");
}

#[test]
fn wrong_signatures_and_keys_are_refused() {
    let r = release();
    // Another key.
    let other = SecretKey::generate().unwrap();
    failed(
        &check_with(&r, &other.public().to_file(), "en"),
        Code::VerifyKeyMismatch,
    );
    // No key in this build.
    let msg = failed(&check_with(&r, "PLACEHOLDER\n", "en"), Code::VerifyNoKey);
    assert!(msg.contains("no release signing key"), "{msg}");
    // SHA256SUMS changed after signing.
    let sums = r.dir.join("SHA256SUMS");
    let mut text = fs::read_to_string(&sums).unwrap();
    let _ = writeln!(text, "{}  more.txt", "a".repeat(64));
    fs::write(&sums, text).unwrap();
    let msg = failed(&check(&r), Code::VerifySignatureInvalid);
    assert!(msg.contains("the signature does not match"), "{msg}");
    // In Vietnamese too: same code, translated text.
    let vi = failed(
        &check_with(&r, &r.key.public().to_file(), "vi"),
        Code::VerifySignatureInvalid,
    );
    assert_ne!(vi, msg, "translated");
}

#[test]
fn a_signed_list_without_release_files_is_refused() {
    let tmp = TempDir::new();
    let dir = tmp.0.join("release");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("LICENSE"), b"MIT").unwrap();
    let key = SecretKey::generate().unwrap();
    sign(&dir, &key);
    let v = Verify {
        key: key.public().to_file(),
        dir,
    };
    let mut out = Vec::new();
    let f = run(&v, &en(), &mut out).unwrap_err();
    assert_eq!(f.code, Code::VerifyFileMissing, "{}", f.message);
    assert!(f.message.contains("plumblog-bundle-v"), "{}", f.message);
}

#[test]
fn a_release_name_with_an_unreadable_version_is_refused() {
    let r = release();
    fs::write(r.dir.join("blog-v0.1.2.3-x.tar.gz"), b"x").unwrap();
    sign(&r.dir, &r.key);
    let msg = failed(&check(&r), Code::VerifyVersionMismatch);
    assert!(msg.contains("blog-v0.1.2.3-x.tar.gz"), "{msg}");
}

#[test]
fn mixed_versions_are_refused() {
    let r = release();
    let stray = "blog-v9.9.9-x86_64-apple-darwin.tar.gz";
    fs::write(r.dir.join(stray), b"x").unwrap();
    sign(&r.dir, &r.key);
    let msg = failed(&check(&r), Code::VerifyVersionMismatch);
    assert!(msg.contains("9.9.9"), "{msg}");
}
