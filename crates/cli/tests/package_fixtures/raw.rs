//! Raw zip writing for the package fixtures: a writer where every header field can be broken,
//! the test theme, and helpers that change one member and zip again.

use plumblog_cli::package;
use plumblog_cli::package::pack::{Built, zip};
use plumblog_cli::release::archive::crc32;
use plumblog_cli::release::minisign::SecretKey;
use plumblog_release::sha256_hex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The release fixtures' test-only keys (`Ed` || key id || seed || public key); they sign
/// nothing real.
pub const TEST_SECRET: &str = "RWRwbHVtdGVzdFO+iGRmYn7TXHYDzDDHGTBeTxKKleJKX9GJvbgx9flKL2YVoy9zdjxjgCxKKlGEZBH4dQrPHelIbY2Z/av6fOc=";
pub const OTHER_SECRET: &str = "RWRvdGhlciBreR+qTOEG0duq2xrOb0TBbnavD+wvoRzHR5EmJxniPN0WqxF6MViXK59jpZ31Fo3dQ7l5b16piyYezWRjbtAAS5Y=";

pub fn key(s: &str) -> SecretKey {
    SecretKey::parse(s).unwrap()
}

/// One member as a raw writer sees it: every field a case may break.
#[derive(Clone)]
pub struct Raw {
    pub name: String,
    pub data: Vec<u8>,
    pub method: u16,
    pub flags: u16,
    pub crc: Option<u32>,
    pub size: Option<u32>,
    pub offset: Option<u32>,
    /// The local header only: another name, method or size than the central entry says.
    pub local_name: Option<String>,
    pub local_method: Option<u16>,
    pub local_size: Option<u32>,
}

pub fn raw(name: &str, data: &[u8]) -> Raw {
    Raw {
        name: name.to_owned(),
        data: data.to_vec(),
        method: 0,
        flags: 0,
        crc: None,
        size: None,
        offset: None,
        local_name: None,
        local_method: None,
        local_size: None,
    }
}

/// The header fields from "version needed" to the name length.
fn fields(flags: u16, method: u16, crc: u32, size: u32, name_len: usize) -> Vec<u8> {
    let mut h = vec![20, 0];
    h.extend_from_slice(&flags.to_le_bytes());
    h.extend_from_slice(&method.to_le_bytes());
    h.extend_from_slice(&[0, 0, 0x21, 0]);
    h.extend_from_slice(&crc.to_le_bytes());
    h.extend_from_slice(&size.to_le_bytes());
    h.extend_from_slice(&size.to_le_bytes());
    h.extend_from_slice(&u16::try_from(name_len).unwrap().to_le_bytes());
    h
}

fn u32_of(n: usize) -> u32 {
    u32::try_from(n).unwrap()
}

/// A zip of `members` with any field overridden; `gap` bytes after the first member,
/// `comment` as the archive comment, `trailer` after the end record.
pub fn raw_zip(members: &[Raw], gap: usize, comment: &[u8], trailer: &[u8]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (i, m) in members.iter().enumerate() {
        let at = u32_of(out.len());
        let crc = m.crc.unwrap_or_else(|| crc32(&m.data));
        let size = m.size.unwrap_or_else(|| u32_of(m.data.len()));
        let shared = fields(m.flags, m.method, crc, size, m.name.len());
        let local_name = m.local_name.as_deref().unwrap_or(&m.name);
        let local = fields(
            m.flags,
            m.local_method.unwrap_or(m.method),
            crc,
            m.local_size.unwrap_or(size),
            local_name.len(),
        );
        out.extend_from_slice(&[0x50, 0x4b, 3, 4]);
        out.extend_from_slice(&local);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(local_name.as_bytes());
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
pub fn built(doc_extra: &[(&str, Value)]) -> Built {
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
pub fn members(b: &Built, k: Option<&SecretKey>) -> Vec<Raw> {
    package::zip::read(&zip(b, k))
        .unwrap()
        .into_iter()
        .map(|(n, d)| raw(&n, &d))
        .collect()
}

pub fn sums_of(ms: &[Raw]) -> Vec<u8> {
    let mut out = String::new();
    for m in ms {
        if !["SHA256SUMS", "minisign.pub", "SHA256SUMS.minisig"].contains(&m.name.as_str()) {
            let _ = writeln!(out, "{}  {}", sha256_hex(&m.data), m.name);
        }
    }
    out.into_bytes()
}

pub fn set(ms: &mut [Raw], name: &str, data: Vec<u8>) {
    ms.iter_mut().find(|m| m.name == name).unwrap().data = data;
}

pub fn plain(ms: &[Raw]) -> Vec<u8> {
    raw_zip(ms, 0, b"", b"")
}
