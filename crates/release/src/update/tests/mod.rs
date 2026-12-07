use super::*;
use crate::Version;
use crate::minisign::release_comment;
use crate::pack::{self, Index, JS_MODULE, Parts, WASM_MODULE, build};
use crate::sums::Sums;

mod gate_tests;
mod plan_tests;
mod wire_tests;

const RUNNING: Version = Version(0, 1, 2);
const RELEASE: Version = Version(0, 2, 0);

/// A valid pack for [`RELEASE`]: three migrations, five assets (two share content and
/// extension, so one hash).
fn pack_of(version: &str, min_from: Option<&str>) -> (Index, Vec<u8>) {
    let s = |x: &str| x.to_string();
    let (mut index, blob) = build(Parts {
        version: s(version),
        commit: "c".repeat(40),
        compatibility_date: s("2026-11-01"),
        main_module: s("index.js"),
        modules: vec![
            (s("index.js"), s(JS_MODULE), b"export default {}".to_vec()),
            (s("index_bg.wasm"), s(WASM_MODULE), b"\0asm".to_vec()),
        ],
        migrations: vec![
            (s("0001_init.sql"), b"CREATE TABLE a(x);".to_vec()),
            (s("0002_more.sql"), b"SELECT 2;".to_vec()),
            (s("0035_update.sql"), b"SELECT 35;".to_vec()),
        ],
        headers: Some(s("/*\n  X-Frame-Options: DENY\n")),
        assets: vec![
            (s("/a.css"), s("text/css"), b"a{}".to_vec()),
            (s("/b.css"), s("text/css"), b"b{}".to_vec()),
            (s("/c.js"), s("text/javascript"), b"c".to_vec()),
            (s("/d.js"), s("text/javascript"), b"d".to_vec()),
            (s("/same.js"), s("text/javascript"), b"c".to_vec()),
        ],
    });
    if let Some(m) = min_from {
        index.min_from = m.to_string();
    }
    index.validate().unwrap();
    (index, blob)
}

fn pack() -> (Index, Vec<u8>) {
    pack_of("0.2.0", None)
}

/// `SHA256SUMS` listing `index` (as these bytes) and the blob, plus the bundle.
fn sums_for(index_bytes: &[u8], index: &Index) -> Sums {
    let v = index.version();
    Sums::parse(&format!(
        "{}  plumblog-v{v}.tar.gz\n{}  {}\n{}  {}\n",
        "0".repeat(64),
        crate::sha256_hex(index_bytes),
        pack::index_name(v),
        index.blob.sha256,
        pack::blob_name(v),
    ))
    .unwrap()
}

fn comment(v: &str) -> String {
    release_comment(1_765_000_000, "SHA256SUMS", v)
}
