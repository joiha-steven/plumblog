//! Encrypted backups, `*.sql.enc` (docs/decisions/2026-12-11-encrypted-backups.md): the owner's
//! X25519 key pair and the chunked file format the weekly job writes too
//! (`crates/worker/js/backup-seal.mjs`; a fixture each way pins that both agree).
//!
//! ```text
//! "PLBENC1\n" | 32 B ephemeral public key | chunk*
//! chunk = 4 B big-endian length | AES-256-GCM(plaintext up to 64 KiB) + 16 B tag
//! key   = HKDF-SHA256(X25519(eph, recipient), salt = eph_pub || recipient_pub, info)
//! nonce = 4 zero bytes | 8 B big-endian counter;  aad = magic | counter | last (1 or 0)
//! ```
//!
//! The last chunk alone carries the flag, so a cut file never reads as a short one; the
//! counter in nonce and AAD makes a dropped or swapped chunk fail its tag.

use plumblog_auth::{base64url, sha256::sha256};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf::{HKDF_SHA256, KeyType, Salt};
use std::io::{self, Read, Write};
use x25519_dalek::{PublicKey as XPublic, StaticSecret};

pub const MAGIC: &[u8; 8] = b"PLBENC1\n";
/// Plaintext bytes per chunk; every chunk but the last is exactly this long.
pub const CHUNK: usize = 64 * 1024;
const TAG: usize = 16;
const HEADER: usize = MAGIC.len() + 32;
const INFO: &[u8] = b"plumblog backup v1";
/// How a public key is written (`site.local.toml`, the site's `backup_recipient` setting).
pub const PUBLIC_PREFIX: &str = "plumblog-backup-public-1:";
/// How the private key file (or `PLUMBLOG_BACKUP_KEY`) holds the secret.
pub const SECRET_PREFIX: &str = "plumblog-backup-secret-1:";

/// A recipient: who a backup is encrypted for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    /// From its written form; `None` for anything else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let raw = base64url::decode(text.trim().strip_prefix(PUBLIC_PREFIX)?)?;
        raw.try_into().ok().map(Self)
    }

    #[must_use]
    pub fn text(&self) -> String {
        format!("{PUBLIC_PREFIX}{}", base64url::encode(&self.0))
    }

    /// The first 8 bytes of its SHA-256, in hex: what a weekly manifest records.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        base64url::hex(&sha256(&self.0)[..8])
    }
}

/// The owner's private key; it never leaves their machine.
pub struct SecretKey(StaticSecret);

impl SecretKey {
    /// A new key from the OS random source.
    ///
    /// # Errors
    /// The random source failed.
    pub fn generate() -> io::Result<Self> {
        Ok(Self(StaticSecret::from(random32()?)))
    }

    /// From the key file's text (surrounding blank space ignored); `None` if it is not one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let raw = base64url::decode(text.trim().strip_prefix(SECRET_PREFIX)?)?;
        let b: [u8; 32] = raw.try_into().ok()?;
        Some(Self(StaticSecret::from(b)))
    }

    /// The key file's text, one line.
    #[must_use]
    pub fn text(&self) -> String {
        format!("{SECRET_PREFIX}{}\n", base64url::encode(self.0.as_bytes()))
    }

    #[must_use]
    pub fn public(&self) -> PublicKey {
        PublicKey(XPublic::from(&self.0).to_bytes())
    }
}

fn random32() -> io::Result<[u8; 32]> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(b)
}

struct Len32;
impl KeyType for Len32 {
    fn len(&self) -> usize {
        32
    }
}

/// The file's AES key from the shared secret and both public keys.
fn file_key(shared: &[u8; 32], eph: &[u8; 32], recipient: &[u8; 32]) -> LessSafeKey {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(eph);
    salt[32..].copy_from_slice(recipient);
    let mut key = [0u8; 32];
    // Expanding 32 bytes from SHA-256 never fails (the limit is 255 * 32).
    let prk = Salt::new(HKDF_SHA256, &salt).extract(shared);
    if let Ok(okm) = prk.expand(&[INFO], Len32) {
        let _ = okm.fill(&mut key);
    }
    // A 32-byte key is always a valid AES-256 key.
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).unwrap_or_else(|_| unreachable!()))
}

fn nonce(n: u64) -> Nonce {
    let mut b = [0u8; 12];
    b[4..].copy_from_slice(&n.to_be_bytes());
    Nonce::assume_unique_for_key(b)
}

fn aad(n: u64, last: bool) -> [u8; 17] {
    let mut b = [0u8; 17];
    b[..8].copy_from_slice(MAGIC);
    b[8..16].copy_from_slice(&n.to_be_bytes());
    b[16] = u8::from(last);
    b
}

/// Encrypts what is written to it into `out`; [`Sealer::finish`] writes the last chunk.
pub struct Sealer<W: Write> {
    out: W,
    key: LessSafeKey,
    buf: Vec<u8>,
    n: u64,
}

impl<W: Write> Sealer<W> {
    /// Writes the header for a new ephemeral key.
    ///
    /// # Errors
    /// The random source or `out` failed.
    pub fn new(mut out: W, to: &PublicKey) -> io::Result<Self> {
        let eph = StaticSecret::from(random32()?);
        let eph_pub = XPublic::from(&eph).to_bytes();
        let shared = eph.diffie_hellman(&XPublic::from(to.0));
        out.write_all(MAGIC)?;
        out.write_all(&eph_pub)?;
        let key = file_key(shared.as_bytes(), &eph_pub, &to.0);
        Ok(Self {
            out,
            key,
            buf: Vec::with_capacity(CHUNK + TAG),
            n: 0,
        })
    }

    /// Seals the first `len` buffered bytes as chunk `n`.
    fn emit(&mut self, len: usize, last: bool) -> io::Result<()> {
        let rest = self.buf.split_off(len);
        let mut chunk = std::mem::replace(&mut self.buf, rest);
        self.key
            .seal_in_place_append_tag(nonce(self.n), Aad::from(aad(self.n, last)), &mut chunk)
            .map_err(|_| io::Error::other("seal"))?;
        let n = u32::try_from(chunk.len()).map_err(io::Error::other)?;
        self.out.write_all(&n.to_be_bytes())?;
        self.out.write_all(&chunk)?;
        self.n += 1;
        Ok(())
    }

    /// Writes the last chunk (empty when the plaintext was) and hands `out` back.
    ///
    /// # Errors
    /// `out` failed.
    pub fn finish(mut self) -> io::Result<W> {
        self.emit(self.buf.len(), true)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        // A full chunk is kept back until more comes: only `finish` knows which one is last.
        while self.buf.len() > CHUNK {
            self.emit(CHUNK, false)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// `plain` sealed for `to`, in memory.
///
/// # Errors
/// The random source failed.
pub fn seal(plain: &[u8], to: &PublicKey) -> io::Result<Vec<u8>> {
    let mut s = Sealer::new(Vec::with_capacity(plain.len() + HEADER + 64), to)?;
    s.write_all(plain)?;
    s.finish()
}

/// Runs `f` on `file`, buffered and sealed for `to` when given, then syncs the file to disk.
///
/// # Errors
/// `f`'s own, or the file's.
pub fn write_file<T, E: From<io::Error>>(
    file: std::fs::File,
    to: Option<&PublicKey>,
    f: impl FnOnce(&mut dyn Write) -> Result<T, E>,
) -> Result<T, E> {
    let mut w = io::BufWriter::new(file);
    let got = match to {
        None => f(&mut w)?,
        Some(to) => {
            let mut s = Sealer::new(&mut w, to)?;
            let got = f(&mut s)?;
            s.finish()?;
            got
        }
    };
    let file = w.into_inner().map_err(io::IntoInnerError::into_error)?;
    file.sync_all()?;
    Ok(got)
}

/// Why an encrypted file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The first chunk fails: made for another key (or its start is damaged).
    WrongKey,
    /// A later chunk fails, is out of order, or something follows the last one.
    Damaged,
    /// The file ends before its last chunk.
    Truncated,
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A code for logs; the owner reads the locale text the caller picks.
        write!(f, "seal.{self:?}")
    }
}

impl std::error::Error for OpenError {}

/// The [`OpenError`] inside an error from [`Opener`], if that is what it is.
#[must_use]
pub fn open_error(e: &io::Error) -> Option<OpenError> {
    e.get_ref()?.downcast_ref::<OpenError>().copied()
}

fn bad(e: OpenError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e)
}

/// Reads `buf` full; false when the input ended before its first byte.
fn fill(r: &mut impl Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut got = 0;
    while got < buf.len() {
        match r.read(&mut buf[got..]) {
            Ok(0) if got == 0 => return Ok(false),
            Ok(0) => return Err(bad(OpenError::Truncated)),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// Decrypts a sealed stream chunk by chunk; reads after the magic (the caller checked it).
pub struct Opener<R: Read> {
    src: R,
    key: LessSafeKey,
    n: u64,
    plain: Vec<u8>,
    at: usize,
    done: bool,
    ahead: Option<[u8; 4]>,
}

impl<R: Read> Opener<R> {
    /// Reads the ephemeral key that follows the magic.
    ///
    /// # Errors
    /// [`OpenError::Truncated`] when it is cut, or `src`'s own error.
    pub fn new(mut src: R, key: &SecretKey) -> io::Result<Self> {
        let mut eph = [0u8; 32];
        if !fill(&mut src, &mut eph)? {
            return Err(bad(OpenError::Truncated));
        }
        let shared = key.0.diffie_hellman(&XPublic::from(eph));
        let key = file_key(shared.as_bytes(), &eph, &key.public().0);
        Ok(Self {
            src,
            key,
            n: 0,
            plain: Vec::new(),
            at: 0,
            done: false,
            ahead: None,
        })
    }

    /// The next chunk into `plain`. The next length is read ahead: a chunk with nothing after
    /// it must be the last, so each chunk is opened once.
    fn next_chunk(&mut self) -> io::Result<()> {
        let len = if let Some(l) = self.ahead.take() {
            l
        } else {
            let mut l = [0u8; 4];
            if !fill(&mut self.src, &mut l)? {
                return Err(bad(OpenError::Truncated));
            }
            l
        };
        let len = u32::from_be_bytes(len) as usize;
        if !(TAG..=CHUNK + TAG).contains(&len) {
            return Err(bad(OpenError::Damaged));
        }
        let mut c = vec![0u8; len];
        if !fill(&mut self.src, &mut c)? {
            return Err(bad(OpenError::Truncated));
        }
        let mut next = [0u8; 4];
        let more = fill(&mut self.src, &mut next)?;
        let Some(p) = self.try_open(&c, !more) else {
            // Only on failure: which way it fails says what happened to the file.
            return Err(bad(match self.try_open(&c, more) {
                Some(_) if !more => OpenError::Truncated,
                None if self.n == 0 => OpenError::WrongKey,
                _ => OpenError::Damaged,
            }));
        };
        if more && p.len() != CHUNK {
            return Err(bad(OpenError::Damaged));
        }
        self.ahead = more.then_some(next);
        self.n += 1;
        self.plain = p;
        self.at = 0;
        self.done = !more;
        Ok(())
    }

    fn try_open(&self, c: &[u8], last: bool) -> Option<Vec<u8>> {
        let mut b = c.to_vec();
        let p = self
            .key
            .open_in_place(nonce(self.n), Aad::from(aad(self.n, last)), &mut b)
            .ok()?;
        Some(p.to_vec())
    }
}

impl<R: Read> Read for Opener<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at == self.plain.len() {
            if self.done {
                return Ok(0);
            }
            self.next_chunk()?;
        }
        let n = out.len().min(self.plain.len() - self.at);
        out[..n].copy_from_slice(&self.plain[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Whether `bytes` start like a sealed file.
#[must_use]
pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// The plaintext of a sealed file held in memory.
///
/// # Errors
/// An [`OpenError`] (see [`open_error`]).
pub fn open(sealed: &[u8], key: &SecretKey) -> io::Result<Vec<u8>> {
    let rest = sealed
        .strip_prefix(MAGIC.as_slice())
        .ok_or_else(|| bad(OpenError::Damaged))?;
    let mut out = Vec::with_capacity(rest.len());
    Opener::new(rest, key)?.read_to_end(&mut out)?;
    Ok(out)
}
