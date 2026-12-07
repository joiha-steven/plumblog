//! The release gate: whether a signed release may be installed over the running version. One
//! function for the status check (`GET /api/v1/update`), the `verify_sums` step and again at
//! `fetch_index`, so the three never disagree.
//!
//! Strictly newer only: a taken-over admin must not be able to replay an older (or the same)
//! release, genuinely signed but perhaps vulnerable.

use super::Code;
use crate::Version;
use crate::minisign::trusted_field;
use crate::pack::{self, Index, PackError, Problem};
use crate::sums::Sums;
use serde::Serialize;

/// What the gate is given. `trusted_comment` must come from a `SHA256SUMS.minisig` whose
/// signatures (file and trusted comment) the caller already verified against the release key.
#[derive(Clone, Copy, Debug)]
pub struct Gate<'a> {
    pub running: Version,
    /// From the GitHub release tag.
    pub release: Version,
    pub sums: &'a Sums,
    pub trusted_comment: &'a str,
    /// The index JSON as downloaded; `None` checks everything up to it.
    pub index: Option<&'a [u8]>,
}

/// Why a release is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Older,
    Same,
    /// The trusted comment's `version:` is missing or not the release's.
    Signature,
    /// `SHA256SUMS` lists no update pack (a release before packs).
    NoPack,
    /// The index JSON's SHA-256 differs from `SHA256SUMS`.
    IndexHash,
    /// The index's blob is not the release's, or its SHA-256 differs from `SHA256SUMS`.
    BlobHash,
    /// A pack format this updater does not know.
    Format(u32),
    /// The index is not valid ([`PackError`] as text) or names another version.
    Pack(String),
    /// The pack needs a newer running version than this one.
    MinFrom(String),
}

/// The status check's `blocked` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    Older,
    Same,
    MinFrom,
    NoPack,
    Format,
    /// Set by the Worker when GitHub does not answer; never from the gate.
    GithubUnreachable,
}

impl Refusal {
    /// The run's error code.
    #[must_use]
    pub fn code(&self) -> Code {
        match self {
            Self::Older | Self::Same => Code::OlderRelease,
            Self::Signature => Code::SignatureInvalid,
            Self::IndexHash | Self::BlobHash => Code::HashMismatch,
            Self::MinFrom(_) => Code::MinFrom,
            Self::NoPack | Self::Format(_) | Self::Pack(_) => Code::PackInvalid,
        }
    }

    /// The status check's `blocked`: `None` for a broken or forged release, which the Worker
    /// reports as an error ([`Self::code`]) rather than as "not installable".
    #[must_use]
    pub fn blocked(&self) -> Option<Blocked> {
        match self {
            Self::Older => Some(Blocked::Older),
            Self::Same => Some(Blocked::Same),
            Self::MinFrom(_) => Some(Blocked::MinFrom),
            Self::NoPack => Some(Blocked::NoPack),
            Self::Format(_) => Some(Blocked::Format),
            Self::Signature | Self::IndexHash | Self::BlobHash | Self::Pack(_) => None,
        }
    }

    /// Technical detail for the run's error and the log.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::Pack(s) => s.clone(),
            Self::MinFrom(v) => format!("min_from {v}"),
            Self::Format(n) => format!("format {n}"),
            other => format!("{other:?}"),
        }
    }
}

/// Checks a release, in this order: newer than running, signed for this version, a pack is
/// listed, and (with the index) the index hash, its validity and format, its version, its
/// `min_from`, and its blob against `SHA256SUMS`. Returns the parsed index when given one.
///
/// # Errors
/// The first [`Refusal`].
pub fn gate(g: &Gate) -> Result<Option<Index>, Refusal> {
    if g.release < g.running {
        return Err(Refusal::Older);
    }
    if g.release == g.running {
        return Err(Refusal::Same);
    }
    let signed = trusted_field(g.trusted_comment, "version").and_then(Version::parse);
    if signed != Some(g.release) {
        return Err(Refusal::Signature);
    }
    let index_name = pack::index_name(g.release);
    let blob_name = pack::blob_name(g.release);
    let (Some(index_sha), Some(blob_sha)) = (g.sums.get(&index_name), g.sums.get(&blob_name))
    else {
        return Err(Refusal::NoPack);
    };
    let Some(bytes) = g.index else {
        return Ok(None);
    };
    if crate::sha256_hex(bytes) != index_sha {
        return Err(Refusal::IndexHash);
    }
    let index = Index::parse(bytes).map_err(|e| match e {
        PackError {
            problem: Problem::Format(n),
            ..
        } => Refusal::Format(n),
        e => Refusal::Pack(e.to_string()),
    })?;
    if index.version() != g.release {
        return Err(Refusal::Pack(format!("index version {}", index.version)));
    }
    // Validated as X.Y.Z by `Index::parse`.
    let min_from =
        Version::parse(&index.min_from).ok_or_else(|| Refusal::Pack("min_from".into()))?;
    if g.running < min_from {
        return Err(Refusal::MinFrom(index.min_from.clone()));
    }
    if index.blob.name != blob_name || index.blob.sha256 != blob_sha {
        return Err(Refusal::BlobHash);
    }
    Ok(Some(index))
}
