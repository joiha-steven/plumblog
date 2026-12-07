//! Checking a release with `WebCrypto`: the `SHA256SUMS.minisig` signatures (file and trusted
//! comment) under the release key, then [`gate`] for everything else. The status page and the
//! run's `verify_sums` and `fetch_index` steps all come through here, so they never disagree.

use plumblog_auth::Crypto as _;
use plumblog_release::Version;
use plumblog_release::minisign::PublicKey;
use plumblog_release::pack::Index;
use plumblog_release::sums::Sums;
use plumblog_release::update::{Code, Gate, Refusal, gate};

use crate::webcrypto::WebCrypto;

/// Why a release is not installable: a gate refusal, or a signature or list that does not
/// hold (never installable, whatever the versions).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Refused(Refusal),
    /// The run's error code, and technical detail for the log.
    Invalid(Code, String),
}

impl Verdict {
    #[must_use]
    pub fn code(&self) -> Code {
        match self {
            Self::Refused(r) => r.code(),
            Self::Invalid(c, _) => *c,
        }
    }

    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::Refused(r) => r.detail(),
            Self::Invalid(_, d) => d.clone(),
        }
    }
}

/// The verified trusted comment of `minisig` over `sums` (both signatures checked).
///
/// # Errors
/// `signature_invalid` with the reason.
pub async fn signature(
    crypto: &WebCrypto,
    key: &PublicKey,
    sums: &[u8],
    minisig: &str,
) -> Result<String, Verdict> {
    let bad = |d: String| Verdict::Invalid(Code::SignatureInvalid, d);
    let (checks, comment) = key
        .checks(minisig, sums)
        .map_err(|e| bad(format!("{e:?}")))?;
    for (i, c) in checks.iter().enumerate() {
        let ok = crypto
            .verify_ed25519(&key.key, &c.message, &c.signature)
            .await
            .map_err(|e| bad(format!("webcrypto: {}", e.detail)))?;
        if !ok {
            let which = if i == 0 { "file" } else { "trusted comment" };
            return Err(bad(format!("{which} signature does not verify")));
        }
    }
    Ok(comment)
}

/// The release, checked: signature, then [`gate`] (with the index when given). Returns the
/// parsed index when given one.
///
/// # Errors
/// The first [`Verdict`].
pub async fn release(
    crypto: &WebCrypto,
    key: &PublicKey,
    running: Version,
    release: Version,
    sums: &str,
    minisig: &str,
    index: Option<&[u8]>,
) -> Result<Option<Index>, Verdict> {
    let comment = signature(crypto, key, sums.as_bytes(), minisig).await?;
    let list = Sums::parse(sums)
        .map_err(|e| Verdict::Invalid(Code::PackInvalid, format!("SHA256SUMS: {e:?}")))?;
    gate(&Gate {
        running,
        release,
        sums: &list,
        trusted_comment: &comment,
        index,
    })
    .map_err(Verdict::Refused)
}
