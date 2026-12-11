//! The encrypted backup format (crates/cli/src/seal.rs, decision 2026-12-11-encrypted-backups):
//! round trips at chunk boundaries, every way a file can be broken, and the two pins against the
//! Worker's writer (crates/worker/js/backup-seal.mjs): a file it wrote opens here, and a file
//! written here is what tools/worker-test/backup-seal.test.mjs opens with `WebCrypto`.

use plumblog_cli::seal::{
    CHUNK, MAGIC, OpenError, PublicKey, Sealer, SecretKey, is_sealed, open, open_error, seal,
};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The fixed test key pair (also in tools/worker-test/backup-seal.test.mjs): secret bytes 1..=32.
pub const TEST_SECRET: &str =
    "plumblog-backup-secret-1:AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA";
pub const TEST_PUBLIC: &str =
    "plumblog-backup-public-1:B6N8vBQgk8i3VdwbEOhstCY3StFqqFPtC9_AsrhtHHw";

pub fn test_key() -> SecretKey {
    SecretKey::parse(TEST_SECRET).unwrap()
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/worker-test/fixtures")
}

/// Deterministic bytes, not all one value, so a swapped chunk would differ.
fn sample(n: usize) -> Vec<u8> {
    (0..n)
        .map(|i| ((i * 7 + i / 251) % 256).try_into().unwrap())
        .collect()
}

fn err(r: std::io::Result<Vec<u8>>) -> OpenError {
    open_error(&r.expect_err("must fail")).expect("an OpenError")
}

/// Chunk `i`'s byte range in a sealed file of `plain_len` bytes.
fn chunk_at(plain_len: usize, i: usize) -> std::ops::Range<usize> {
    let full = CHUNK + 4 + 16;
    let start = MAGIC.len() + 32 + i * full;
    let len = if (i + 1) * CHUNK < plain_len || plain_len == (i + 1) * CHUNK {
        full
    } else {
        4 + 16 + plain_len - i * CHUNK
    };
    start..start + len
}

#[test]
fn the_test_key_pair_matches_its_public_half() {
    let k = test_key();
    assert_eq!(k.public().text(), TEST_PUBLIC);
    assert_eq!(PublicKey::parse(TEST_PUBLIC), Some(k.public()));
    assert_eq!(SecretKey::parse(&k.text()).unwrap().public(), k.public());
    assert_eq!(k.public().fingerprint().len(), 16);
    for bad in [
        "",
        "plumblog-backup-public-1:",
        "plumblog-backup-public-1:AAAA",
        TEST_SECRET,
    ] {
        assert!(PublicKey::parse(bad).is_none(), "{bad}");
    }
    assert!(SecretKey::parse(TEST_PUBLIC).is_none());
}

#[test]
fn round_trips_at_every_chunk_boundary() {
    let to = test_key().public();
    for n in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK + 17, 5 * CHUNK] {
        let plain = sample(n);
        let s = seal(&plain, &to).unwrap();
        assert!(is_sealed(&s));
        let chunks = n.div_ceil(CHUNK).max(1);
        assert_eq!(s.len(), MAGIC.len() + 32 + n + chunks * 20, "{n} bytes");
        assert_eq!(open(&s, &test_key()).unwrap(), plain, "{n} bytes");
    }
    // Written in odd pieces: the same chunking.
    let plain = sample(2 * CHUNK + 5);
    let mut w = Sealer::new(Vec::new(), &to).unwrap();
    for piece in plain.chunks(999) {
        w.write_all(piece).unwrap();
    }
    assert_eq!(open(&w.finish().unwrap(), &test_key()).unwrap(), plain);
}

#[test]
fn each_file_has_its_own_key() {
    let to = test_key().public();
    let a = seal(b"same", &to).unwrap();
    let b = seal(b"same", &to).unwrap();
    assert_ne!(a, b);
}

#[test]
fn another_key_fails_on_the_first_chunk() {
    let s = seal(&sample(3 * CHUNK), &test_key().public()).unwrap();
    let other = SecretKey::generate().unwrap();
    assert_eq!(err(open(&s, &other)), OpenError::WrongKey);
}

#[test]
fn a_changed_byte_anywhere_fails() {
    let n = 2 * CHUNK + 10;
    let s = seal(&sample(n), &test_key().public()).unwrap();
    // In the ephemeral key, the first chunk, the middle one and the last one.
    for (at, want) in [
        (MAGIC.len() + 3, OpenError::WrongKey),
        (chunk_at(n, 0).start + 40, OpenError::WrongKey),
        (chunk_at(n, 1).start + 40, OpenError::Damaged),
        (chunk_at(n, 2).end - 1, OpenError::Damaged),
    ] {
        let mut t = s.clone();
        t[at] ^= 1;
        assert_eq!(err(open(&t, &test_key())), want, "byte {at}");
    }
}

#[test]
fn a_cut_file_is_truncated_never_short() {
    let n = 2 * CHUNK + 10;
    let s = seal(&sample(n), &test_key().public()).unwrap();
    // Mid-header, mid-chunk, right after a whole chunk, and the last chunk dropped.
    for cut in [
        MAGIC.len() + 5,
        chunk_at(n, 1).start + 100,
        chunk_at(n, 1).start,
        chunk_at(n, 2).start,
    ] {
        assert_eq!(
            err(open(&s[..cut], &test_key())),
            OpenError::Truncated,
            "cut at {cut}"
        );
    }
    // Something after the last chunk.
    let mut more = s.clone();
    more.extend_from_slice(&s[chunk_at(n, 2)]);
    assert_eq!(err(open(&more, &test_key())), OpenError::Damaged);
}

#[test]
fn a_swapped_or_dropped_middle_chunk_fails() {
    let n = 3 * CHUNK + 10;
    let s = seal(&sample(n), &test_key().public()).unwrap();
    let (a, b) = (chunk_at(n, 1), chunk_at(n, 2));
    let mut swapped = s[..a.start].to_vec();
    swapped.extend_from_slice(&s[b.clone()]);
    swapped.extend_from_slice(&s[a.clone()]);
    swapped.extend_from_slice(&s[b.end..]);
    assert_eq!(err(open(&swapped, &test_key())), OpenError::Damaged);
    let mut dropped = s[..a.start].to_vec();
    dropped.extend_from_slice(&s[a.end..]);
    assert_eq!(err(open(&dropped, &test_key())), OpenError::Damaged);
    // The last chunk moved up to replace the middle ones: right flag, wrong counter.
    let mut early = s[..a.start].to_vec();
    early.extend_from_slice(&s[chunk_at(n, 3)]);
    assert_eq!(err(open(&early, &test_key())), OpenError::Damaged);
}

/// A part the Worker's weekly job wrote for the test key (tools/worker-test/backup-seal.test.mjs
/// with `BLESS=1`) opens here, and its plaintext is a dump.
#[test]
fn a_part_the_worker_wrote_opens_here() {
    let dir = fixtures().join("site-backup-sealed");
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["encrypted"], true);
    assert_eq!(manifest["recipient"], test_key().public().fingerprint());
    let mut text = Vec::new();
    for p in manifest["parts"].as_array().unwrap() {
        let body = std::fs::read(dir.join(p["name"].as_str().unwrap())).unwrap();
        text.extend(open(&body, &test_key()).unwrap());
    }
    let text = String::from_utf8(text).unwrap();
    assert!(text.starts_with("-- plumblog database dump, format 1\n"));
    assert!(text.ends_with("-- end of plumblog dump\n"));
}

/// The file tools/worker-test/backup-seal.test.mjs opens with `WebCrypto`: two chunks, the last
/// short, of [`sample`] bytes (the test makes the same). `BLESS=1` writes a new one; otherwise
/// the one there must still open to them.
#[test]
fn a_file_written_here_is_what_the_worker_test_opens() {
    let file = fixtures().join("sealed-by-rust.bin.enc");
    let plain = sample(CHUNK + 1234);
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(&file, seal(&plain, &test_key().public()).unwrap()).unwrap();
    }
    assert_eq!(
        open(&std::fs::read(&file).unwrap(), &test_key()).unwrap(),
        plain
    );
}
