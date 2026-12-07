//! minisign keys and signatures, legacy algorithm `Ed` only (pure Ed25519 over the whole
//! file), so releases verify with the real tool: `minisign -V -m SHA256SUMS -p minisign.pub`.
//!
//! Formats (minisign 0.12, `src/minisign.c` and the README "Signature format" section):
//! - public key: `untrusted comment: ...`, then base64(`Ed` || key id (8) || public key (32));
//! - signature: `untrusted comment: ...`, base64(`Ed` || key id || signature (64)),
//!   `trusted comment: <text>`, base64(global signature (64)) where the global signature signs
//!   signature || text, so the trusted comment cannot be swapped.
//!
//! Parsing only: [`PublicKey::checks`] returns the two Ed25519 checks, and the caller runs
//! them with its own backend (ring in `blog`, `WebCrypto` in the Worker, which is async).

use crate::base64;

/// The marker `release/minisign.pub` holds until the owner generates the real key.
pub const PLACEHOLDER: &str = "PLACEHOLDER";
pub const ALG_LEGACY: &[u8; 2] = b"Ed";
/// minisign's default (`BLAKE2b-512` prehash); not supported: no `BLAKE2b` in the tree.
const ALG_PREHASHED: &[u8; 2] = b"ED";
pub const UNTRUSTED: &str = "untrusted comment: ";
pub const TRUSTED: &str = "trusted comment: ";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    pub key_id: [u8; 8],
    pub key: [u8; 32],
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyError {
    /// The file is the placeholder: no release key yet.
    Placeholder,
    Malformed(&'static str),
}

/// What is wrong with the shape of a `.minisig`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Malformed {
    Empty,
    NoCommentLine,
    NotBase64,
    WrongLength,
    NoTrustedComment,
    GlobalNotBase64,
    GlobalWrongLength,
    UnknownAlgorithm,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SigError {
    Malformed(Malformed),
    /// A prehashed (`ED`) signature; releases are signed with the legacy algorithm.
    Prehashed,
    /// Signed by another key: hex key ids, minisign's way (`want` is ours).
    KeyMismatch {
        want: String,
        got: String,
    },
    /// The file signature or the trusted comment signature does not verify.
    Invalid,
}

/// A parsed legacy `.minisig`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub key_id: [u8; 8],
    /// Ed25519 signature of the file.
    pub signature: [u8; 64],
    pub trusted_comment: String,
    /// Ed25519 signature of `signature || trusted_comment`.
    pub global: [u8; 64],
}

/// One Ed25519 verification the caller must run with the public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check<'a> {
    pub message: std::borrow::Cow<'a, [u8]>,
    pub signature: [u8; 64],
}

/// minisign prints key ids as the little-endian u64 in uppercase hex.
#[must_use]
pub fn key_id_hex(id: &[u8; 8]) -> String {
    format!("{:016X}", u64::from_le_bytes(*id))
}

/// The trusted comment releases are signed with: minisign's `timestamp:N\tfile:NAME` plus
/// `\tversion:X.Y.Z`, so a signature cannot be moved onto a folder of another version.
#[must_use]
pub fn release_comment(timestamp: u64, file: &str, version: &str) -> String {
    format!("timestamp:{timestamp}\tfile:{file}\tversion:{version}")
}

/// The value of `name` in a tab-separated `key:value` trusted comment, if exactly once.
#[must_use]
pub fn trusted_field<'a>(comment: &'a str, name: &str) -> Option<&'a str> {
    let mut found = comment
        .split('\t')
        .filter_map(|f| f.split_once(':'))
        .filter(|(k, _)| *k == name)
        .map(|(_, v)| v);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The meaningful line: comments and blank lines are not part of a public key.
fn payload_line(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with(UNTRUSTED))
}

fn array<const N: usize>(b: &[u8]) -> [u8; N] {
    let mut a = [0; N];
    a.copy_from_slice(b);
    a
}

impl PublicKey {
    /// A minisign public key file (or its base64 line alone).
    ///
    /// # Errors
    /// [`KeyError::Placeholder`] for the placeholder file, else `Malformed`.
    pub fn parse(text: &str) -> Result<Self, KeyError> {
        let line = payload_line(text).ok_or(KeyError::Malformed("empty"))?;
        if line == PLACEHOLDER {
            return Err(KeyError::Placeholder);
        }
        let raw = base64::decode(line).ok_or(KeyError::Malformed("not base64"))?;
        if raw.len() != 42 {
            return Err(KeyError::Malformed("wrong length"));
        }
        if &raw[..2] != ALG_LEGACY {
            return Err(KeyError::Malformed("not an Ed25519 key"));
        }
        Ok(Self {
            key_id: array(&raw[2..10]),
            key: array(&raw[10..]),
        })
    }

    /// The public key file, as `minisign -G` writes it.
    #[must_use]
    pub fn to_file(&self) -> String {
        let mut raw = ALG_LEGACY.to_vec();
        raw.extend_from_slice(&self.key_id);
        raw.extend_from_slice(&self.key);
        format!(
            "{UNTRUSTED}minisign public key {}\n{}\n",
            key_id_hex(&self.key_id),
            base64::encode(&raw)
        )
    }

    /// Parses `minisig`, checks it names this key, and returns the two checks that must both
    /// verify under [`Self::key`] (the file signature over `data`, then the global signature
    /// over signature || trusted comment), with the trusted comment. Any failed check is
    /// [`SigError::Invalid`].
    ///
    /// # Errors
    /// [`SigError`] other than `Invalid`.
    pub fn checks<'a>(
        &self,
        minisig: &str,
        data: &'a [u8],
    ) -> Result<([Check<'a>; 2], String), SigError> {
        let sig = Signature::parse(minisig)?;
        if sig.key_id != self.key_id {
            return Err(SigError::KeyMismatch {
                want: key_id_hex(&self.key_id),
                got: key_id_hex(&sig.key_id),
            });
        }
        let mut signed = sig.signature.to_vec();
        signed.extend_from_slice(sig.trusted_comment.as_bytes());
        Ok((
            [
                Check {
                    message: data.into(),
                    signature: sig.signature,
                },
                Check {
                    message: signed.into(),
                    signature: sig.global,
                },
            ],
            sig.trusted_comment,
        ))
    }

    /// [`Self::checks`] run with a synchronous backend: `verify(key, message, signature)`.
    ///
    /// # Errors
    /// [`SigError`].
    pub fn verify_with(
        &self,
        minisig: &str,
        data: &[u8],
        verify: impl Fn(&[u8; 32], &[u8], &[u8; 64]) -> bool,
    ) -> Result<String, SigError> {
        let (checks, comment) = self.checks(minisig, data)?;
        for c in &checks {
            if !verify(&self.key, &c.message, &c.signature) {
                return Err(SigError::Invalid);
            }
        }
        Ok(comment)
    }
}

impl Signature {
    /// A legacy `.minisig`. The shape is checked before the algorithm, as minisign does.
    ///
    /// # Errors
    /// `Malformed`, or `Prehashed` for an `ED` signature.
    pub fn parse(minisig: &str) -> Result<Self, SigError> {
        let bad = |m| SigError::Malformed(m);
        let mut lines = minisig.lines();
        let first = lines.next().ok_or(bad(Malformed::Empty))?;
        if !first.starts_with(UNTRUSTED) {
            return Err(bad(Malformed::NoCommentLine));
        }
        let sig = lines
            .next()
            .and_then(base64::decode)
            .ok_or(bad(Malformed::NotBase64))?;
        if sig.len() != 74 {
            return Err(bad(Malformed::WrongLength));
        }
        let comment = lines
            .next()
            .and_then(|l| l.strip_prefix(TRUSTED))
            .ok_or(bad(Malformed::NoTrustedComment))?;
        let global = lines
            .next()
            .and_then(base64::decode)
            .ok_or(bad(Malformed::GlobalNotBase64))?;
        if global.len() != 64 {
            return Err(bad(Malformed::GlobalWrongLength));
        }
        if &sig[..2] == ALG_PREHASHED {
            return Err(SigError::Prehashed);
        }
        if &sig[..2] != ALG_LEGACY {
            return Err(bad(Malformed::UnknownAlgorithm));
        }
        Ok(Self {
            key_id: array(&sig[2..10]),
            signature: array(&sig[10..]),
            trusted_comment: comment.to_string(),
            global: array(&global),
        })
    }
}

/// Real minisign output, shared by this crate's parse tests and blog's ring verify test.
#[doc(hidden)]
pub mod vectors {
    // Made with the real minisign 0.12 (Homebrew), `minisign -G -W`, then
    // `minisign -S -l -t "plumblog test vector"` (legacy) and `minisign -S -t prehashed`
    // over SUMS; `minisign -V` verifies the legacy one. blog's tests verify them with ring.
    pub const PUB: &str = "untrusted comment: minisign public key 9F7E54B071C4E541\n\
        RWRB5cRxsFR+n5KScdS+8hJoqv3apQa/VW2cxRS4nEcw/9x6TFMn38/y\n";
    pub const SUMS: &[u8] = b"abc123  plumblog-bundle-v0.1.0.tar.gz\n";
    pub const SIG: &str = "untrusted comment: signature from minisign secret key\n\
        RWRB5cRxsFR+n7OMUDooobNBdY6tpDLDbkrj5x2Ivf87v+ovRLWKAgVj3mwrbSrTiAqDXpp1o3sIG7fV6wuuDQG8tfL87h5U/AU=\n\
        trusted comment: plumblog test vector\n\
        sU5bojq5ZoayM9zmEwGFYh+FXwn23yaJwEXSmFVpflrofHhHC5fwIyRyzN371FUSq/Mu6Kh/PIW05rI++YmMAQ==\n";
    pub const PREHASHED: &str = "untrusted comment: signature from minisign secret key\n\
        RURB5cRxsFR+n7at2fLQCGEu/u6IJ8EFom0/kuv613fpF6QPhR/szCF4OGANylTLxm023mirrb1t02SzJ4ytLhj28bJRn5NbtA0=\n\
        trusted comment: prehashed\n\
        V5NqMP27kOXR/a0S112wEDh4q1KzLz+9OCW2r+bibDft4eiIetS+NTLI2zzp4GDq+u4E+fqnfp+v3w5tyf+nDQ==\n";
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::vectors::{PREHASHED, PUB, SIG, SUMS};

    #[test]
    fn real_minisign_vectors_parse() {
        let pk = PublicKey::parse(PUB).unwrap();
        assert_eq!(key_id_hex(&pk.key_id), "9F7E54B071C4E541");
        assert_eq!(pk.to_file(), PUB.replace("        ", ""));
        let (checks, comment) = pk.checks(SIG, SUMS).unwrap();
        assert_eq!(comment, "plumblog test vector");
        assert_eq!(&*checks[0].message, SUMS);
        // The global check binds the signature and the trusted comment.
        let sig = Signature::parse(SIG).unwrap();
        assert_eq!(checks[0].signature, sig.signature);
        assert_eq!(checks[1].signature, sig.global);
        assert_eq!(&checks[1].message[..64], &sig.signature[..]);
        assert_eq!(&checks[1].message[64..], b"plumblog test vector");
        // A swapped trusted comment changes the message the global signature must cover.
        let swapped = SIG.replace("plumblog test vector", "plumblog test vectoR");
        let (other, _) = pk.checks(&swapped, SUMS).unwrap();
        assert_ne!(other[1].message, checks[1].message);
        assert_eq!(other[1].signature, checks[1].signature);
    }

    #[test]
    fn prehashed_is_refused() {
        assert_eq!(Signature::parse(PREHASHED), Err(SigError::Prehashed));
        let pk = PublicKey::parse(PUB).unwrap();
        assert_eq!(pk.checks(PREHASHED, SUMS).unwrap_err(), SigError::Prehashed);
    }

    #[test]
    fn key_id_mismatch_names_both_keys() {
        let mut pk = PublicKey::parse(PUB).unwrap();
        pk.key_id[0] ^= 1;
        assert_eq!(
            pk.checks(SIG, SUMS).unwrap_err(),
            SigError::KeyMismatch {
                want: key_id_hex(&pk.key_id),
                got: "9F7E54B071C4E541".into()
            }
        );
    }

    #[test]
    fn backend_result_decides() {
        let pk = PublicKey::parse(PUB).unwrap();
        assert_eq!(
            pk.verify_with(SIG, SUMS, |_, _, _| true).unwrap(),
            "plumblog test vector"
        );
        assert_eq!(
            pk.verify_with(SIG, SUMS, |_, _, _| false),
            Err(SigError::Invalid)
        );
        // Only the global check fails: still invalid.
        let n = std::cell::Cell::new(0);
        let second_fails = |_: &[u8; 32], _: &[u8], _: &[u8; 64]| {
            n.set(n.get() + 1);
            n.get() == 1
        };
        assert_eq!(
            pk.verify_with(SIG, SUMS, second_fails),
            Err(SigError::Invalid)
        );
    }

    #[test]
    fn malformed_signatures() {
        let m = |s: &str| Signature::parse(s).unwrap_err();
        assert_eq!(m(""), SigError::Malformed(Malformed::Empty));
        assert_eq!(m("x\n"), SigError::Malformed(Malformed::NoCommentLine));
        assert_eq!(
            m("untrusted comment: a\n!!\n"),
            SigError::Malformed(Malformed::NotBase64)
        );
        assert_eq!(
            m("untrusted comment: a\nRWRB\n"),
            SigError::Malformed(Malformed::WrongLength)
        );
        let lines: Vec<&str> = SIG.lines().collect();
        let no_trusted = format!("{}\n{}\nx\n{}\n", lines[0], lines[1], lines[3]);
        assert_eq!(
            m(&no_trusted),
            SigError::Malformed(Malformed::NoTrustedComment)
        );
        let short_global = format!("{}\n{}\n{}\nZm9v\n", lines[0], lines[1], lines[2]);
        assert_eq!(
            m(&short_global),
            SigError::Malformed(Malformed::GlobalWrongLength)
        );
        let no_global = format!("{}\n{}\n{}\n", lines[0], lines[1], lines[2]);
        assert_eq!(
            m(&no_global),
            SigError::Malformed(Malformed::GlobalNotBase64)
        );
        let mut raw = base64::decode(lines[1]).unwrap();
        raw[1] = b'x';
        let unknown = format!(
            "{}\n{}\n{}\n{}\n",
            lines[0],
            base64::encode(&raw),
            lines[2],
            lines[3]
        );
        assert_eq!(
            m(&unknown),
            SigError::Malformed(Malformed::UnknownAlgorithm)
        );
    }

    #[test]
    fn release_comment_fields() {
        let c = release_comment(7, "SHA256SUMS", "0.1.2");
        assert_eq!(c, "timestamp:7\tfile:SHA256SUMS\tversion:0.1.2");
        assert_eq!(trusted_field(&c, "version"), Some("0.1.2"));
        assert_eq!(trusted_field(&c, "file"), Some("SHA256SUMS"));
        assert_eq!(
            trusted_field("timestamp:1\tfile:SHA256SUMS", "version"),
            None
        );
        // Twice is ambiguous, so neither counts.
        assert_eq!(
            trusted_field("version:0.1.2\tversion:0.1.3", "version"),
            None
        );
    }

    #[test]
    fn placeholder_and_malformed_keys() {
        assert_eq!(
            PublicKey::parse("PLACEHOLDER\n"),
            Err(KeyError::Placeholder)
        );
        assert_eq!(
            PublicKey::parse("untrusted comment: x\nPLACEHOLDER\n"),
            Err(KeyError::Placeholder)
        );
        assert!(matches!(PublicKey::parse(""), Err(KeyError::Malformed(_))));
        assert!(matches!(
            PublicKey::parse("RWRB5cRxsFR+n5KScdS+8hJoqv3apQa/VW2cxRS4nEcw/9x6TFMn38"),
            Err(KeyError::Malformed(_))
        ));
    }
}
