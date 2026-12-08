//! The shared package zip fixtures (`crates/cli/tests/package-fixtures/`, decision
//! 2026-12-08-package-zip): every case's zip and expected answer. This file generates them
//! (deterministic: Ed25519 signs deterministically) and runs every case through the Rust rules;
//! tools/package-test/zip.test.mjs runs the same cases through crates/worker/js/packages-zip.mjs.
//! `PLUMBLOG_WRITE_FIXTURES=1` rewrites the files; review the diff, it is the contract.

use plumblog_cli::package::pack::{Built, zip};
use plumblog_cli::package::{self, comment};
use plumblog_cli::release::archive::crc32;
use plumblog_cli::release::minisign::SecretKey;
use plumblog_release::sha256_hex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

/// The release fixtures' test-only keys (`Ed` || key id || seed || public key); they sign
/// nothing real.
const TEST_SECRET: &str = "RWRwbHVtdGVzdFO+iGRmYn7TXHYDzDDHGTBeTxKKleJKX9GJvbgx9flKL2YVoy9zdjxjgCxKKlGEZBH4dQrPHelIbY2Z/av6fOc=";
const OTHER_SECRET: &str = "RWRvdGhlciBreR+qTOEG0duq2xrOb0TBbnavD+wvoRzHR5EmJxniPN0WqxF6MViXK59jpZ31Fo3dQ7l5b16piyYezWRjbtAAS5Y=";

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/package-fixtures")
}

fn key(s: &str) -> SecretKey {
    SecretKey::parse(s).unwrap()
}

/// One member as a raw writer sees it: every field a case may break.
#[derive(Clone)]
struct Raw {
    name: String,
    data: Vec<u8>,
    method: u16,
    flags: u16,
    crc: Option<u32>,
    size: Option<u32>,
    offset: Option<u32>,
}

fn raw(name: &str, data: &[u8]) -> Raw {
    Raw {
        name: name.to_owned(),
        data: data.to_vec(),
        method: 0,
        flags: 0,
        crc: None,
        size: None,
        offset: None,
    }
}

fn u32_of(n: usize) -> u32 {
    u32::try_from(n).unwrap()
}

/// A zip of `members` with any field overridden; `gap` bytes after the first member,
/// `comment` as the archive comment, `trailer` after the end record.
fn raw_zip(members: &[Raw], gap: usize, comment: &[u8], trailer: &[u8]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (i, m) in members.iter().enumerate() {
        let at = u32_of(out.len());
        let crc = m.crc.unwrap_or_else(|| crc32(&m.data));
        let size = m.size.unwrap_or_else(|| u32_of(m.data.len()));
        let mut shared = vec![20, 0];
        shared.extend_from_slice(&m.flags.to_le_bytes());
        shared.extend_from_slice(&m.method.to_le_bytes());
        shared.extend_from_slice(&[0, 0, 0x21, 0]);
        shared.extend_from_slice(&crc.to_le_bytes());
        shared.extend_from_slice(&size.to_le_bytes());
        shared.extend_from_slice(&size.to_le_bytes());
        shared.extend_from_slice(&u16::try_from(m.name.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&[0x50, 0x4b, 3, 4]);
        out.extend_from_slice(&shared);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(m.name.as_bytes());
        out.extend_from_slice(&m.data);
        if i == 0 {
            out.extend(std::iter::repeat_n(0u8, gap));
        }
        dir.extend_from_slice(&[0x50, 0x4b, 1, 2, 20, 0]);
        dir.extend_from_slice(&shared);
        dir.extend_from_slice(&[0; 12]);
        dir.extend_from_slice(&m.offset.unwrap_or(at).to_le_bytes());
        dir.extend_from_slice(m.name.as_bytes());
    }
    let start = u32_of(out.len());
    let n = u16::try_from(members.len()).unwrap().to_le_bytes();
    out.extend_from_slice(&dir);
    out.extend_from_slice(&[0x50, 0x4b, 5, 6, 0, 0, 0, 0]);
    out.extend_from_slice(&n);
    out.extend_from_slice(&n);
    out.extend_from_slice(&u32_of(dir.len()).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&u16::try_from(comment.len()).unwrap().to_le_bytes());
    out.extend_from_slice(comment);
    out.extend_from_slice(trailer);
    out
}

/// The test theme: a document naming two files.
fn built(doc_extra: &[(&str, Value)]) -> Built {
    let files: BTreeMap<String, Vec<u8>> =
        [b"body{color:#222}".to_vec(), b"wOF2 test font".to_vec()]
            .into_iter()
            .map(|b| (sha256_hex(&b), b))
            .collect();
    let shas: Vec<&String> = files.keys().collect();
    let mut doc = json!({
        "api": 2, "name": "paper", "version": "1.2.0", "id": "test/paper",
        "hash": "0".repeat(64), "files": {"theme.toml.json": "{}"},
        "assets": {"assets/a.css": shas[0], "assets/f.woff2": shas[1]},
    });
    for (k, v) in doc_extra {
        doc[*k] = v.clone();
    }
    Built {
        id: "test/paper".into(),
        version: "1.2.0".into(),
        body: serde_json::to_vec(&doc).unwrap(),
        files,
    }
}

/// The members `zip` writes, as raw entries, so a case can change one and re-zip.
fn members(b: &Built, k: Option<&SecretKey>) -> Vec<Raw> {
    package::zip::read(&zip(b, k))
        .unwrap()
        .into_iter()
        .map(|(n, d)| raw(&n, &d))
        .collect()
}

fn sums_of(ms: &[Raw]) -> Vec<u8> {
    let mut out = String::new();
    for m in ms {
        if !["SHA256SUMS", "minisign.pub", "SHA256SUMS.minisig"].contains(&m.name.as_str()) {
            let _ = writeln!(out, "{}  {}", sha256_hex(&m.data), m.name);
        }
    }
    out.into_bytes()
}

fn set(ms: &mut [Raw], name: &str, data: Vec<u8>) {
    ms.iter_mut().find(|m| m.name == name).unwrap().data = data;
}

fn plain(ms: &[Raw]) -> Vec<u8> {
    raw_zip(ms, 0, b"", b"")
}

/// Each case: name, zip, expected `{ok: {...}}` or `{error: reason}`.
fn cases() -> Vec<(&'static str, Vec<u8>, Value)> {
    let (test_key, other_key) = (key(TEST_SECRET), key(OTHER_SECRET));
    let theme = built(&[]);
    let signed = members(&theme, Some(&test_key));
    let unsigned = members(&theme, None);
    let ok = |signer: Value| json!({"ok": {"id": "test/paper", "version": "1.2.0", "files": 2, "signer": signer}});
    let err = |r: &str| json!({"error": r});
    let blob = theme.files.keys().next().unwrap().clone();
    let mut out: Vec<(&'static str, Vec<u8>, Value)> = vec![
        (
            "signed",
            zip(&theme, Some(&test_key)),
            ok(json!("747365746D756C70")),
        ),
        ("unsigned", zip(&theme, None), ok(Value::Null)),
    ];
    // Tampering: a file, the document, the sums (re-hashed, signature kept), another key.
    let mut m = signed.clone();
    set(&mut m, &blob, b"body{color:red}".to_vec());
    out.push(("tampered-file", plain(&m), err("hash")));
    let mut m = signed.clone();
    set(
        &mut m,
        "package.json",
        built(&[("name", json!("evil"))]).body,
    );
    out.push(("tampered-document", plain(&m), err("hash")));
    let mut m = signed.clone();
    set(
        &mut m,
        "package.json",
        built(&[("name", json!("evil"))]).body,
    );
    let s = sums_of(&m);
    set(&mut m, "SHA256SUMS", s);
    out.push(("tampered-sums-old-signature", plain(&m), err("signature")));
    let mut m = signed.clone();
    let sig = other_key.sign(
        &m.iter().find(|x| x.name == "SHA256SUMS").unwrap().data,
        &comment("test/paper", "1.2.0"),
    );
    set(&mut m, "SHA256SUMS.minisig", sig.into_bytes());
    out.push(("signed-by-other-key", plain(&m), err("signature")));
    for (name, id, version) in [
        ("comment-other-package", "test/other", "1.2.0"),
        ("comment-other-version", "test/paper", "1.1.0"),
    ] {
        let mut m = signed.clone();
        let sums = m
            .iter()
            .find(|x| x.name == "SHA256SUMS")
            .unwrap()
            .data
            .clone();
        set(
            &mut m,
            "SHA256SUMS.minisig",
            test_key.sign(&sums, &comment(id, version)).into_bytes(),
        );
        out.push((name, plain(&m), err("comment")));
    }
    let half: Vec<Raw> = signed
        .iter()
        .filter(|x| x.name != "SHA256SUMS.minisig")
        .cloned()
        .collect();
    out.push(("half-signed", plain(&half), err("half_signed")));
    let mut m = signed.clone();
    set(
        &mut m,
        "minisign.pub",
        b"untrusted comment: x\nnot a key\n".to_vec(),
    );
    out.push(("bad-public-key", plain(&m), err("key")));
    out.extend(hostile(&unsigned, &blob));
    out
}

/// Container and name tricks, on the unsigned package (its sums still list every member).
fn hostile(unsigned: &[Raw], blob: &str) -> Vec<(&'static str, Vec<u8>, Value)> {
    let err = |r: &str| json!({"error": r});
    let mut c = Vec::new();
    for (case, name) in [
        ("path-dotdot", "../package.json"),
        ("path-absolute", "/etc/passwd"),
        ("path-folder", "files/aaaa"),
        ("path-backslash", "a\\b"),
    ] {
        let mut m = unsigned.to_vec();
        m.push(raw(name, b"x"));
        c.push((case, plain(&m), err("name")));
    }
    let mut m = unsigned.to_vec();
    m.iter_mut().find(|x| x.name == blob).unwrap().name = blob.to_uppercase();
    c.push(("path-uppercase-hash", plain(&m), err("name")));
    let mut m = unsigned.to_vec();
    m.push(m[0].clone());
    c.push(("duplicate-member", plain(&m), err("duplicate")));
    let one = |f: &dyn Fn(&mut Raw)| {
        let mut m = unsigned.to_vec();
        f(&mut m[0]);
        plain(&m)
    };
    c.push(("zip-bomb-deflate", one(&|x| x.method = 8), err("method")));
    c.push(("encrypted", one(&|x| x.flags = 1), err("flags")));
    c.push((
        "zip64-marker",
        one(&|x| x.size = Some(0xffff_ffff)),
        err("zip64"),
    ));
    c.push((
        "size-claim-huge",
        one(&|x| x.size = Some(0x7fff_0000)),
        err("layout"),
    ));
    c.push(("crc-wrong", one(&|x| x.crc = Some(1)), err("crc")));
    let mut m = unsigned.to_vec();
    m[1].offset = Some(0);
    c.push(("overlapping-entries", plain(&m), err("layout")));
    c.push((
        "hidden-bytes",
        raw_zip(unsigned, 7, b"", b""),
        err("layout"),
    ));
    c.push((
        "archive-comment",
        raw_zip(unsigned, 0, b"hi", b""),
        err("not_zip"),
    ));
    c.push((
        "trailing-bytes",
        raw_zip(unsigned, 0, b"", b"junk"),
        err("not_zip"),
    ));
    c.push((
        "not-a-zip",
        b"plain text, not a zip at all".to_vec(),
        err("not_zip"),
    ));
    let many: Vec<Raw> = (0..501).map(|i| raw(&format!("{i:064x}"), b"")).collect();
    c.push(("too-many-members", plain(&many), err("too_many")));
    c.extend(listing(unsigned, blob));
    c
}

/// The sums and the document against the members.
fn listing(unsigned: &[Raw], blob: &str) -> Vec<(&'static str, Vec<u8>, Value)> {
    let err = |r: &str| json!({"error": r});
    let resum = |mut m: Vec<Raw>| {
        let s = sums_of(&m);
        set(&mut m, "SHA256SUMS", s);
        plain(&m)
    };
    let without = |n: &str| {
        unsigned
            .iter()
            .filter(|x| x.name != n)
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut c = vec![
        (
            "missing-sums",
            plain(&without("SHA256SUMS")),
            err("missing"),
        ),
        (
            "missing-document",
            resum(without("package.json")),
            err("missing"),
        ),
        ("listed-file-absent", plain(&without(blob)), err("unlisted")),
    ];
    let extra = raw(&sha256_hex(b"extra"), b"extra");
    let mut m = unsigned.to_vec();
    m.push(extra.clone());
    c.push(("unlisted-file", plain(&m), err("unlisted")));
    let mut m = unsigned.to_vec();
    m.push(extra);
    c.push(("unused-file", resum(m), err("asset_extra")));
    c.push((
        "asset-not-in-zip",
        resum(without(blob)),
        err("asset_missing"),
    ));
    let mut m = unsigned.to_vec();
    set(&mut m, "SHA256SUMS", b"not a sums line\n".to_vec());
    c.push(("sums-malformed", plain(&m), err("sums")));
    for (case, body) in [
        ("document-not-json", b"{".to_vec()),
        (
            "document-no-id",
            serde_json::to_vec(&json!({"version": "1.0.0", "assets": {}})).unwrap(),
        ),
    ] {
        let mut m = unsigned.to_vec();
        set(&mut m, "package.json", body);
        c.push((case, resum(m), err("document")));
    }
    let mut m = unsigned.to_vec();
    set(&mut m, "package.json", vec![b' '; 257 * 1024 + 1]);
    c.push(("document-too-large", resum(m), err("too_large")));
    c
}

fn answer(r: Result<package::Package, package::Reason>) -> Value {
    match r {
        Ok(p) => json!({"ok": {
            "id": p.id, "version": p.version, "files": p.files.len(),
            "signer": p.signer.map(|s| s.key_id),
        }}),
        Err(r) => json!({"error": r.as_str()}),
    }
}

#[test]
fn fixtures_are_generated_and_every_case_holds() {
    let cases = cases();
    let write = std::env::var("PLUMBLOG_WRITE_FIXTURES").is_ok_and(|v| v == "1");
    let mut manifest = Vec::new();
    for (name, bytes, expect) in &cases {
        let file = format!("{name}.zip");
        let at = dir().join(&file);
        if write {
            std::fs::create_dir_all(dir()).unwrap();
            std::fs::write(&at, bytes).unwrap();
        } else {
            let disk = std::fs::read(&at)
                .unwrap_or_else(|e| panic!("{file}: {e} (PLUMBLOG_WRITE_FIXTURES=1 writes it)"));
            assert!(
                disk == *bytes,
                "{file} differs from the generator (PLUMBLOG_WRITE_FIXTURES=1 rewrites it)"
            );
        }
        assert_eq!(answer(package::read(bytes)), *expect, "case {name}");
        manifest.push(json!({"name": name, "file": file, "expect": expect}));
    }
    let text = serde_json::to_string_pretty(&json!({"cases": manifest})).unwrap() + "\n";
    let path = dir().join("manifest.json");
    if write {
        std::fs::write(&path, &text).unwrap();
    } else {
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text,
            "manifest.json is stale (PLUMBLOG_WRITE_FIXTURES=1)"
        );
    }
    let mut on_disk: Vec<String> = std::fs::read_dir(dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let mut want: Vec<String> = cases
        .iter()
        .map(|(n, _, _)| format!("{n}.zip"))
        .chain(["manifest.json".to_owned()])
        .collect();
    want.sort();
    assert_eq!(on_disk, want, "a fixture file no case makes");
}

/// A scratch folder, removed after the test.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("plumblog-pack-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The bundled theme, packed and signed with a fresh key, reads back with every file and the
/// key that signed it; the same folder packed unsigned reads as unsigned; a second keygen in
/// the same folder never overwrites the key.
#[test]
fn pack_keygen_verify_round_trip() {
    use plumblog_cli::package::pack::{
        KeygenArgs, PackArgs, VerifyArgs, keygen_to, pack_to, verify_to,
    };
    use plumblog_cli::text::Text;
    let text = Text::new("en");
    let tmp = Temp::new("round-trip");
    let spring = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    let mut out = Vec::new();
    keygen_to(&text, &KeygenArgs { dir: tmp.0.clone() }, &mut out).unwrap();
    let again = keygen_to(&text, &KeygenArgs { dir: tmp.0.clone() }, &mut out).unwrap_err();
    assert_eq!(again.code.as_str(), "package.key_exists");
    let key = Some(tmp.0.join("package.key"));
    let a = PackArgs {
        dir: spring.clone(),
        key,
        out: tmp.0.clone(),
    };
    let zip_path = pack_to(&text, &a, &mut out).unwrap();
    let p = package::read(&std::fs::read(&zip_path).unwrap()).unwrap();
    assert_eq!(p.id, "plumblog/spring");
    assert!(!p.files.is_empty());
    let public = std::fs::read_to_string(tmp.0.join("minisign.pub")).unwrap();
    assert_eq!(p.signer.map(|s| s.public_key), Some(public));
    verify_to(&text, &VerifyArgs { zip: zip_path }, &mut out).unwrap();
    let a = PackArgs {
        dir: spring,
        key: None,
        out: tmp.0.clone(),
    };
    let unsigned = pack_to(&text, &a, &mut out).unwrap();
    assert_eq!(
        package::read(&std::fs::read(unsigned).unwrap())
            .unwrap()
            .signer,
        None
    );
    let said = String::from_utf8(out).unwrap();
    assert!(
        said.contains("signed with key") && said.contains("unsigned"),
        "{said}"
    );
}
