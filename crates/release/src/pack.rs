//! The update pack: what the admin updater installs without unpacking a `.tar.gz` (decision
//! 2026-12-07-update-pack). Two release files, both listed in the signed `SHA256SUMS`:
//!
//! - `plumblog-update-vX.Y.Z.blob`: the Worker modules raw, then the migrations raw (file-name
//!   order), then every asset as standard padded base64 (path order), back to back;
//! - `plumblog-update-vX.Y.Z.json`: the [`Index`], the offset and length of each part in the
//!   blob, so the Worker range-reads a part and streams it to the Cloudflare API as is. Assets
//!   are pre-encoded because the asset upload API takes base64 only, and their Cloudflare hash
//!   is in the index so the Worker hashes nothing.
//!
//! [`Index::validate`] checks the index alone; [`Index::verify_blob`] checks it against the
//! blob.

use crate::{Version, base64, sha256_hex};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const FORMAT: u32 = 1;
/// The oldest release whose admin updater can install this pack: 0.1.2 is the first release
/// with the updater. Raise it (a code change, with a why comment here) when a pack needs
/// something older updaters lack.
pub const MIN_FROM: &str = "0.1.2";
/// v0.1.1's index is 23 KB; this leaves room for a hundred times the assets.
pub const MAX_INDEX_BYTES: usize = 4 * 1024 * 1024;
/// Largest asset Workers static assets accept (wrangler's `MAX_ASSET_SIZE`, as `blog deploy`).
pub const MAX_ASSET_BYTES: u64 = 25 * 1024 * 1024;
/// Far above any Worker (the paid plan's limit is 10 MB compressed); only bounds the numbers.
pub const MAX_MODULE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_MIGRATION_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_HEADERS_BYTES: usize = 256 * 1024;
/// Workers static assets' file limit on the paid plan.
pub const MAX_ASSETS: usize = 100_000;
pub const MAX_BLOB_BYTES: u64 = 1024 * 1024 * 1024;
pub const JS_MODULE: &str = "application/javascript+module";
pub const WASM_MODULE: &str = "application/wasm";

#[must_use]
pub fn blob_name(v: Version) -> String {
    format!("plumblog-update-{}.blob", v.tag())
}

#[must_use]
pub fn index_name(v: Version) -> String {
    format!("plumblog-update-{}.json", v.tag())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub format: u32,
    pub version: String,
    /// The release commit, 40 lowercase hex.
    pub commit: String,
    /// The oldest running version that may install this pack ([`MIN_FROM`] when built).
    pub min_from: String,
    pub blob: Blob,
    pub worker: Worker,
    pub migrations: Vec<Migration>,
    pub assets: Assets,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blob {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worker {
    pub main_module: String,
    pub compatibility_date: String,
    pub modules: Vec<Module>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub name: String,
    pub content_type: String,
    pub offset: u64,
    pub length: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Migration {
    pub name: String,
    pub offset: u64,
    pub length: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assets {
    /// `assets/_headers`, sent as `assets.config._headers`.
    pub headers: Option<String>,
    pub files: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    /// `/theme/spring/x.woff2`.
    pub path: String,
    /// Cloudflare's asset hash, [`asset_hash`].
    pub hash: String,
    /// Bytes of the asset itself.
    pub size: u64,
    pub content_type: String,
    /// Where its base64 text is in the blob.
    pub offset: u64,
    pub length: u64,
}

/// What is wrong with a pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    TooLarge,
    /// The JSON parser's message (technical, not translated).
    Json(String),
    Format(u32),
    Version,
    MinFrom,
    Commit,
    BlobName,
    Hash,
    Date,
    Name,
    ContentType,
    MainModule,
    NoWasm,
    Empty,
    Duplicate,
    Order,
    /// Bytes of the blob that no entry covers before this one.
    Gap,
    /// This entry starts inside the previous one.
    Overlap,
    /// The last entry does not end at the blob's size.
    End,
    /// An asset's length is not the base64 length of its size.
    Length,
    /// The blob's size or SHA-256 differs from the index.
    BlobDiffers,
    /// An asset's hash, recomputed from the blob, differs from the index.
    HashDiffers,
}

/// A refused pack: where (`blob`, `module index.js`, `asset /x.css`, ...) and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackError {
    pub at: String,
    pub problem: Problem,
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {:?}", self.at, self.problem)
    }
}

fn err<T>(at: impl Into<String>, problem: Problem) -> Result<T, PackError> {
    Err(PackError {
        at: at.into(),
        problem,
    })
}

/// The asset hash Cloudflare's upload session keys on: the first 32 hex characters of the
/// SHA-256 of base64(content) followed by the extension. The direct upload docs ask for 32
/// hex characters per file; wrangler (`hashFile`) hashes the same input with BLAKE3, also cut
/// to 32. Any stable content hash works: it is the key the upload session compares to decide
/// which files are missing.
/// <https://developers.cloudflare.com/workers/static-assets/direct-upload/>
#[must_use]
pub fn asset_hash(bytes: &[u8], path: &str) -> String {
    asset_hash_base64(base64::encode(bytes).as_bytes(), path)
}

/// [`asset_hash`] from the base64 text the blob holds, without decoding it.
#[must_use]
pub fn asset_hash_base64(b64: &[u8], path: &str) -> String {
    // As wrangler: the extension too, so identical bytes served with different types (an
    // empty a.css and b.js) are different assets.
    let ext = std::path::Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut input = b64.to_vec();
    input.extend_from_slice(ext.as_bytes());
    let mut h = sha256_hex(&input);
    h.truncate(32);
    h
}

#[derive(Deserialize)]
struct FormatOnly {
    format: u32,
}

impl Index {
    /// Parses and [`Self::validate`]s an index file.
    ///
    /// # Errors
    /// [`PackError`].
    pub fn parse(bytes: &[u8]) -> Result<Self, PackError> {
        if bytes.len() > MAX_INDEX_BYTES {
            return err("index", Problem::TooLarge);
        }
        // The format first, so a newer pack says so instead of failing on a new field.
        let format = serde_json::from_slice::<FormatOnly>(bytes)
            .map(|f| f.format)
            .or_else(|e| err("index", Problem::Json(e.to_string())))?;
        if format != FORMAT {
            return err("format", Problem::Format(format));
        }
        let index: Self = serde_json::from_slice(bytes)
            .or_else(|e| err("index", Problem::Json(e.to_string())))?;
        index.validate()?;
        Ok(index)
    }

    /// The index file's bytes: compact JSON in field order, one final newline; the same index
    /// always gives the same bytes.
    ///
    /// # Panics
    /// Never: every field serializes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec(self).expect("index serializes");
        out.push(b'\n');
        out
    }

    /// The release version.
    ///
    /// # Panics
    /// Never on a validated index.
    #[must_use]
    pub fn version(&self) -> Version {
        Version::parse(&self.version).expect("validated version")
    }

    /// The blob bytes of one entry.
    ///
    /// # Panics
    /// Never for an entry of a validated index and a blob of its size.
    #[must_use]
    pub fn part(blob: &[u8], offset: u64, length: u64) -> &[u8] {
        let start = usize::try_from(offset).expect("offset fits");
        let end = usize::try_from(offset + length).expect("length fits");
        &blob[start..end]
    }

    /// Checks `blob` against this (validated) index: size, SHA-256, and every asset's hash
    /// recomputed from its base64 text.
    ///
    /// # Errors
    /// [`Problem::BlobDiffers`] or [`Problem::HashDiffers`].
    pub fn verify_blob(&self, blob: &[u8]) -> Result<(), PackError> {
        if blob.len() as u64 != self.blob.size || sha256_hex(blob) != self.blob.sha256 {
            return err("blob", Problem::BlobDiffers);
        }
        for f in &self.assets.files {
            let b64 = Self::part(blob, f.offset, f.length);
            if is_base64_of(b64, f.size) && asset_hash_base64(b64, &f.path) == f.hash {
                continue;
            }
            return err(format!("asset {}", f.path), Problem::HashDiffers);
        }
        Ok(())
    }
}

mod build;
#[cfg(test)]
mod tests;
mod validate;

pub use build::{Parts, build};
use validate::is_base64_of;
