//! Release signatures in `blog`: the shared parser (`plumblog_release::minisign`, also used
//! by the Worker) with ring's Ed25519, and signing for `blog-release`.
//!
//! The secret is our own compact form for one CI secret: base64(`Ed` || key id || seed (32) ||
//! public key (32)), unencrypted.

use super::reason::Reason;
use plumblog_release::minisign::{ALG_LEGACY, Malformed, TRUSTED, UNTRUSTED};
pub use plumblog_release::minisign::{KeyError, PLACEHOLDER, PublicKey, key_id_hex};
use plumblog_release::{base64, minisign as shared};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};

#[derive(Debug, PartialEq, Eq)]
pub enum SigError {
    Malformed(Reason),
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

impl From<shared::SigError> for SigError {
    fn from(e: shared::SigError) -> Self {
        match e {
            shared::SigError::Malformed(m) => Self::Malformed(match m {
                Malformed::Empty => Reason::SigEmpty,
                Malformed::NoCommentLine => Reason::SigNoCommentLine,
                Malformed::NotBase64 => Reason::SigNotBase64,
                Malformed::WrongLength => Reason::SigWrongLength,
                Malformed::NoTrustedComment => Reason::SigNoTrustedComment,
                Malformed::GlobalNotBase64 => Reason::SigGlobalNotBase64,
                Malformed::GlobalWrongLength => Reason::SigGlobalWrongLength,
                Malformed::UnknownAlgorithm => Reason::SigUnknownAlgorithm,
            }),
            shared::SigError::Prehashed => Self::Prehashed,
            shared::SigError::KeyMismatch { want, got } => Self::KeyMismatch { want, got },
            shared::SigError::Invalid => Self::Invalid,
        }
    }
}

/// Verifies a `.minisig` over `data` with `key` (key id, file signature, trusted comment
/// signature, as `minisign -V`); returns the trusted comment.
///
/// # Errors
/// [`SigError`].
pub fn verify(key: &PublicKey, minisig: &str, data: &[u8]) -> Result<String, SigError> {
    key.verify_with(minisig, data, |pk, message, sig| {
        UnparsedPublicKey::new(&ED25519, pk)
            .verify(message, sig)
            .is_ok()
    })
    .map_err(SigError::from)
}

/// A signing key. Debug never shows the seed.
pub struct SecretKey {
    key_id: [u8; 8],
    pair: Ed25519KeyPair,
    seed: [u8; 32],
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretKey({})", key_id_hex(&self.key_id))
    }
}

impl SecretKey {
    /// A new key from the OS random source.
    ///
    /// # Errors
    /// The random source failed.
    pub fn generate() -> Result<Self, String> {
        let mut seed = [0; 32];
        let mut key_id = [0; 8];
        getrandom::getrandom(&mut seed).map_err(|e| e.to_string())?;
        getrandom::getrandom(&mut key_id).map_err(|e| e.to_string())?;
        Self::from_parts(key_id, seed)
    }

    fn from_parts(key_id: [u8; 8], seed: [u8; 32]) -> Result<Self, String> {
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed).map_err(|e| e.to_string())?;
        Ok(Self { key_id, pair, seed })
    }

    /// The secret string (`PLUMBLOG_RELEASE_KEY`).
    ///
    /// # Errors
    /// A fixed reason; the value itself is never echoed.
    pub fn parse(secret: &str) -> Result<Self, &'static str> {
        let raw = base64::decode(secret).ok_or("not base64")?;
        if raw.len() != 74 || &raw[..2] != ALG_LEGACY {
            return Err("not a blog-release key");
        }
        let mut key_id = [0; 8];
        key_id.copy_from_slice(&raw[2..10]);
        let mut seed = [0; 32];
        seed.copy_from_slice(&raw[10..42]);
        let key = Self::from_parts(key_id, seed).map_err(|_| "not an Ed25519 seed")?;
        // The public half is stored too, so a damaged secret is caught here, not at verify.
        if key.pair.public_key().as_ref() != &raw[42..] {
            return Err("its public key does not match its seed");
        }
        Ok(key)
    }

    #[must_use]
    pub fn to_secret(&self) -> String {
        let mut raw = ALG_LEGACY.to_vec();
        raw.extend_from_slice(&self.key_id);
        raw.extend_from_slice(&self.seed);
        raw.extend_from_slice(self.pair.public_key().as_ref());
        base64::encode(&raw)
    }

    #[must_use]
    pub fn public(&self) -> PublicKey {
        let mut key = [0; 32];
        key.copy_from_slice(self.pair.public_key().as_ref());
        PublicKey {
            key_id: self.key_id,
            key,
        }
    }

    /// A legacy (`Ed`) `.minisig` of `data`, as `minisign -S -l -t <comment>` writes it.
    /// `trusted_comment` must be one line.
    #[must_use]
    pub fn sign(&self, data: &[u8], trusted_comment: &str) -> String {
        let comment: String = trusted_comment
            .chars()
            .filter(|c| *c != '\n' && *c != '\r')
            .collect();
        let sig = self.pair.sign(data);
        let mut line = ALG_LEGACY.to_vec();
        line.extend_from_slice(&self.key_id);
        line.extend_from_slice(sig.as_ref());
        let mut signed = sig.as_ref().to_vec();
        signed.extend_from_slice(comment.as_bytes());
        let global = self.pair.sign(&signed);
        format!(
            "{UNTRUSTED}signature from blog-release secret key\n{}\n{TRUSTED}{comment}\n{}\n",
            base64::encode(&line),
            base64::encode(global.as_ref())
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plumblog_release::minisign::vectors::{PREHASHED, PUB, SIG, SUMS};

    #[test]
    fn real_minisign_vectors_verify_with_ring() {
        let pk = PublicKey::parse(PUB).unwrap();
        assert_eq!(verify(&pk, SIG, SUMS).unwrap(), "plumblog test vector");
        assert_eq!(verify(&pk, SIG, b"abc124  x\n"), Err(SigError::Invalid));
        assert_eq!(verify(&pk, PREHASHED, SUMS), Err(SigError::Prehashed));
        // Another trusted comment under the same global signature.
        let swapped = SIG.replace("plumblog test vector", "plumblog test vectoR");
        assert_eq!(verify(&pk, &swapped, SUMS), Err(SigError::Invalid));
        assert_eq!(
            verify(&pk, "x\n", SUMS),
            Err(SigError::Malformed(Reason::SigNoCommentLine))
        );
    }

    #[test]
    fn our_signatures_verify_and_bind_the_key_id() {
        let k = SecretKey::generate().unwrap();
        let again = SecretKey::parse(&k.to_secret()).unwrap();
        assert_eq!(again.public(), k.public());
        let sig = k.sign(SUMS, "timestamp:1\tfile:SHA256SUMS");
        let pk = PublicKey::parse(&k.public().to_file()).unwrap();
        assert_eq!(
            verify(&pk, &sig, SUMS).unwrap(),
            "timestamp:1\tfile:SHA256SUMS"
        );
        let other = SecretKey::generate().unwrap().public();
        assert!(matches!(
            verify(&other, &sig, SUMS),
            Err(SigError::KeyMismatch { .. })
        ));
        // Same key id, another key: the signature itself fails.
        let forged = PublicKey {
            key_id: k.public().key_id,
            key: other.key,
        };
        assert_eq!(verify(&forged, &sig, SUMS), Err(SigError::Invalid));
        assert!(SecretKey::parse("x").is_err());
        let mut bad = k.to_secret().into_bytes();
        bad[60] = if bad[60] == b'A' { b'B' } else { b'A' };
        assert!(SecretKey::parse(std::str::from_utf8(&bad).unwrap()).is_err());
    }
}
