//! The fixture files of `crates/release/fixtures/`: a signed test release, tampered and hostile
//! variants. Deterministic (Ed25519 signs deterministically, the pack build sorts), so the
//! committed bytes are checked against a fresh build; `PLUMBLOG_WRITE_FIXTURES=1` rewrites them.

use plumblog_cli::release::minisign::SecretKey;
use plumblog_release::minisign::{release_comment, vectors};
use plumblog_release::pack::{JS_MODULE, Parts, WASM_MODULE, build};
use plumblog_release::{base64, sha256_hex};
use std::fmt::Write as _;

/// Test-only keys (`Ed` || key id || seed || public key); they sign nothing real.
const TEST_SECRET: &str = "RWRwbHVtdGVzdFO+iGRmYn7TXHYDzDDHGTBeTxKKleJKX9GJvbgx9flKL2YVoy9zdjxjgCxKKlGEZBH4dQrPHelIbY2Z/av6fOc=";
const OTHER_SECRET: &str = "RWRvdGhlciBreR+qTOEG0duq2xrOb0TBbnavD+wvoRzHR5EmJxniPN0WqxF6MViXK59jpZ31Fo3dQ7l5b16piyYezWRjbtAAS5Y=";
const TS: u64 = 1_765_000_000;
const BUNDLE: &str = "plumblog-bundle-v0.2.0.tar.gz";

pub type Files = Vec<(String, Vec<u8>)>;

fn s(x: &str) -> String {
    x.to_string()
}

fn parts(version: &str) -> Parts {
    Parts {
        version: s(version),
        commit: s("0123456789abcdef0123456789abcdef01234567"),
        compatibility_date: s("2026-11-01"),
        main_module: s("entry.mjs"),
        modules: vec![
            (
                s("entry.mjs"),
                s(JS_MODULE),
                b"import w from './index.js';\nexport default w;\n".to_vec(),
            ),
            (
                s("index.js"),
                s(JS_MODULE),
                b"export default {};\n".to_vec(),
            ),
            (
                s("index_bg.wasm"),
                s(WASM_MODULE),
                b"\0asm\x01\0\0\0".to_vec(),
            ),
        ],
        migrations: vec![
            (s("0001_init.sql"), b"CREATE TABLE a(x);\n".to_vec()),
            (
                s("0035_update.sql"),
                b"-- why\nCREATE TABLE b(y);\nINSERT INTO b VALUES (';');\n".to_vec(),
            ),
        ],
        headers: Some(s("/*\n  X-Frame-Options: DENY\n")),
        assets: vec![
            (s("/a.css"), s("text/css"), b"a{}".to_vec()),
            (s("/b.css"), s("text/css"), b"b{color:red}".to_vec()),
            (s("/c.js"), s("text/javascript"), b"c".to_vec()),
            (
                s("/fonts/x.woff2"),
                s("font/woff2"),
                vec![0, 1, 2, 3, 255, 254],
            ),
            (s("/img/@2x+y.png"), s("image/png"), vec![137, 80, 78, 71]),
            (s("/noext"), s("application/octet-stream"), b"xy".to_vec()),
            (s("/same.js"), s("text/javascript"), b"c".to_vec()),
        ],
    }
}

fn key(secret: &str) -> SecretKey {
    SecretKey::parse(secret).expect("fixture key")
}

/// `SHA256SUMS` with the bundle line first, as package-release sorts.
fn sums(lines: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = format!("{}  {BUNDLE}\n", sha256_hex(b"bundle"));
    for (name, bytes) in lines {
        let _ = writeln!(out, "{}  {name}", sha256_hex(bytes));
    }
    out.into_bytes()
}

fn comment(version: &str) -> String {
    release_comment(TS, "SHA256SUMS", version)
}

/// A signed folder: `SHA256SUMS` and its `.minisig` for `version`.
fn signed(files: &mut Files, dir: &str, sums: Vec<u8>, version: &str) {
    let sig = key(TEST_SECRET).sign(&sums, &comment(version));
    files.push((format!("{dir}/sums.minisig"), sig.into_bytes()));
    files.push((format!("{dir}/sums"), sums));
}

/// `minisig` with line `line` (0-based) base64-decoded, edited, re-encoded.
fn edit_line(minisig: &str, line: usize, f: impl Fn(&mut Vec<u8>)) -> Vec<u8> {
    let mut lines: Vec<String> = minisig.lines().map(String::from).collect();
    let mut raw = base64::decode(&lines[line]).expect("base64 line");
    f(&mut raw);
    lines[line] = base64::encode(&raw);
    (lines.join("\n") + "\n").into_bytes()
}

fn signatures(files: &mut Files, release_sums: &[u8]) {
    let test = key(TEST_SECRET);
    let good = test.sign(release_sums, &comment("0.2.0"));
    let mut add = |name: &str, bytes: Vec<u8>| files.push((format!("sig/{name}"), bytes));
    add(
        "other-key.minisig",
        key(OTHER_SECRET)
            .sign(release_sums, &comment("0.2.0"))
            .into_bytes(),
    );
    add(
        "swapped-comment.minisig",
        good.replace("version:0.2.0", "version:0.3.0").into_bytes(),
    );
    add(
        "no-version.minisig",
        test.sign(release_sums, &format!("timestamp:{TS}\tfile:SHA256SUMS"))
            .into_bytes(),
    );
    add(
        "other-version.minisig",
        test.sign(release_sums, &comment("0.1.5")).into_bytes(),
    );
    add(
        "dup-version.minisig",
        test.sign(release_sums, &(comment("0.2.0") + "\tversion:0.2.0"))
            .into_bytes(),
    );
    add("sig-bitflip.minisig", edit_line(&good, 1, |r| r[20] ^= 1));
    add(
        "global-bitflip.minisig",
        edit_line(&good, 3, |r| r[5] ^= 0x80),
    );
    add("keyid-flip.minisig", edit_line(&good, 1, |r| r[2] ^= 1));
    add("unknown-alg.minisig", edit_line(&good, 1, |r| r[1] = b'x'));
    add(
        "global-short.minisig",
        edit_line(&good, 3, |r| r.truncate(63)),
    );
    add("crlf.minisig", good.replace('\n', "\r\n").into_bytes());
    let lines: Vec<&str> = good.lines().collect();
    add(
        "no-trusted.minisig",
        format!("{}\n{}\ntrusted: x\n{}\n", lines[0], lines[1], lines[3]).into_bytes(),
    );
    let mut flipped = release_sums.to_vec();
    flipped[3] ^= 1;
    add("sums-bitflip", flipped);
}

/// Every fixture file, by path under `crates/release/fixtures/`.
pub fn files() -> Files {
    let mut f = Files::new();
    let pub_file = |k: &SecretKey| k.public().to_file().into_bytes();
    f.push(("keys/test.pub".into(), pub_file(&key(TEST_SECRET))));
    f.push(("keys/other.pub".into(), pub_file(&key(OTHER_SECRET))));
    f.push((
        "keys/real.pub".into(),
        vectors::PUB.replace("        ", "").into_bytes(),
    ));
    f.push(("real/sums".into(), vectors::SUMS.to_vec()));
    f.push((
        "real/sums.minisig".into(),
        vectors::SIG.replace("        ", "").into_bytes(),
    ));
    f.push((
        "real/prehashed.minisig".into(),
        vectors::PREHASHED.replace("        ", "").into_bytes(),
    ));

    let (index, blob) = build(parts("0.2.0"));
    index.validate().expect("valid fixture pack");
    let index_bytes = index.to_bytes();
    let release_sums = sums(&[
        ("plumblog-update-v0.2.0.json", &index_bytes),
        ("plumblog-update-v0.2.0.blob", &blob),
    ]);
    f.push((
        "release/plumblog-update-v0.2.0.json".into(),
        index_bytes.clone(),
    ));
    f.push(("release/plumblog-update-v0.2.0.blob".into(), blob.clone()));
    signed(&mut f, "release", release_sums.clone(), "0.2.0");

    let (old, old_blob) = build(parts("0.1.5"));
    let old_bytes = old.to_bytes();
    f.push(("old/plumblog-update-v0.1.5.json".into(), old_bytes.clone()));
    f.push(("old/plumblog-update-v0.1.5.blob".into(), old_blob.clone()));
    signed(
        &mut f,
        "old",
        sums(&[
            ("plumblog-update-v0.1.5.json", &old_bytes),
            ("plumblog-update-v0.1.5.blob", &old_blob),
        ]),
        "0.1.5",
    );

    signatures(&mut f, &release_sums);
    f.push((
        "sums/too-large.txt".into(),
        format!("{}  {}\n", "a".repeat(64), "b".repeat(200))
            .repeat(250)
            .into_bytes(),
    ));

    let value = serde_json::to_value(&index).unwrap();
    let pack = super::hostile::files(&value);
    let find = |name: &str| {
        pack.iter()
            .find(|(p, _)| p == name)
            .map(|(_, b)| b.clone())
            .unwrap()
    };
    // A blob of the right size with one bit off; and one whose asset text differs while the
    // index's blob hash matches it.
    let mut flipped = blob.clone();
    flipped[0] ^= 1;
    f.push(("pack/blob-bitflip.blob".into(), flipped));
    let b_css = &index.assets.files[1];
    let mut tampered = blob.clone();
    tampered[usize::try_from(b_css.offset).unwrap()] ^= 0x02;
    let mut t_index = index.clone();
    t_index.blob.sha256 = sha256_hex(&tampered);
    f.push(("pack/asset-tampered.json".into(), t_index.to_bytes()));
    f.push(("pack/asset-tampered.blob".into(), tampered));

    let pack_line = |bytes: &[u8]| {
        sums(&[
            ("plumblog-update-v0.2.0.json", bytes),
            ("plumblog-update-v0.2.0.blob", &blob),
        ])
    };
    signed(&mut f, "gate/no-pack", sums(&[]), "0.2.0");
    signed(
        &mut f,
        "gate/blob-hash",
        sums(&[
            ("plumblog-update-v0.2.0.json", &index_bytes),
            ("plumblog-update-v0.2.0.blob", b"another blob"),
        ]),
        "0.2.0",
    );
    for (dir, file) in [
        ("format2", "pack/format-2.json"),
        ("bad-index", "pack/gap.json"),
        ("json-index", "pack/unknown-field.json"),
    ] {
        signed(
            &mut f,
            &format!("gate/{dir}"),
            pack_line(&find(file)),
            "0.2.0",
        );
    }
    signed(&mut f, "gate/wrong-version", pack_line(&old_bytes), "0.2.0");
    f.extend(pack);
    f
}
