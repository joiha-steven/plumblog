//! Package zips (docs/decisions/2026-12-08-package-zip.md): one signed file per theme or plugin
//! version, the same for the admin upload, the one-click update and `blog theme install`.
//! [`read`] holds the rules; crates/worker/js/packages-zip.mjs is its JS twin, and both run the
//! fixtures in crates/cli/tests/package-fixtures/, so a rule changed on one side fails the other.

pub mod pack;
mod strict;
pub mod zip;

use crate::release::minisign;
use plumblog_model::package_store::{MAX_THEME_UPLOAD, PackageKind};
use plumblog_release::minisign::{PublicKey, key_id_hex, trusted_field};
use plumblog_release::sums::Sums;
use plumblog_release::{is_lower_hex, sha256_hex};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The built document.
pub const DOCUMENT: &str = "package.json";
/// The signed list of every other member.
pub const SUMS: &str = "SHA256SUMS";
/// The author's minisign public key.
pub const PUBLIC_KEY: &str = "minisign.pub";
/// The minisign signature of [`SUMS`].
pub const SIGNATURE: &str = "SHA256SUMS.minisig";
/// A zip's largest size: one file's own cap.
pub const MAX_ZIP: usize = plumblog_model::package_store::MAX_FILE_BYTES;
/// Most members: `SHA256SUMS` lines fit its 64 KiB cap.
pub const MAX_MEMBERS: usize = 500;

/// Why a zip is refused, one name per rule (the fixtures' `error`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    NotZip,
    TooLarge,
    TooMany,
    Layout,
    Zip64,
    Flags,
    Method,
    Crc,
    Name,
    Duplicate,
    Missing,
    Sums,
    Unlisted,
    Hash,
    Document,
    AssetMissing,
    AssetExtra,
    HalfSigned,
    Key,
    Signature,
    Comment,
}

impl Reason {
    /// The fixture and log name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotZip => "not_zip",
            Self::TooLarge => "too_large",
            Self::TooMany => "too_many",
            Self::Layout => "layout",
            Self::Zip64 => "zip64",
            Self::Flags => "flags",
            Self::Method => "method",
            Self::Crc => "crc",
            Self::Name => "name",
            Self::Duplicate => "duplicate",
            Self::Missing => "missing",
            Self::Sums => "sums",
            Self::Unlisted => "unlisted",
            Self::Hash => "hash",
            Self::Document => "document",
            Self::AssetMissing => "asset_missing",
            Self::AssetExtra => "asset_extra",
            Self::HalfSigned => "half_signed",
            Self::Key => "key",
            Self::Signature => "signature",
            Self::Comment => "comment",
        }
    }
}

/// Who signed a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    /// minisign's key id, 16 uppercase hex.
    pub key_id: String,
    /// The public key file as shipped.
    pub public_key: String,
}

/// A package read from its zip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// The document's `kind`; a document without one is a theme.
    pub kind: PackageKind,
    pub id: String,
    pub version: String,
    /// `package.json` as stored.
    pub document: Vec<u8>,
    /// Each file by its SHA-256.
    pub files: BTreeMap<String, Vec<u8>>,
    pub signer: Option<Signer>,
}

/// The trusted comment a package is signed with.
#[must_use]
pub fn comment(id: &str, version: &str) -> String {
    format!("package:{id}\tversion:{version}")
}

/// The document's kind, id, version and asset SHA-256s.
fn document(bytes: &[u8]) -> Result<(PackageKind, String, String, BTreeSet<String>), Reason> {
    if bytes.len() > MAX_THEME_UPLOAD {
        return Err(Reason::TooLarge);
    }
    let v = strict::parse(bytes).map_err(|_| Reason::Document)?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let (id, version) = s("id").zip(s("version")).ok_or(Reason::Document)?;
    let kind = match v.get("kind") {
        None => PackageKind::Theme,
        Some(k) => k
            .as_str()
            .and_then(PackageKind::parse)
            .ok_or(Reason::Document)?,
    };
    let assets = match v.get("assets") {
        None => BTreeSet::new(),
        Some(Value::Object(m)) => m
            .values()
            .map(|x| x.as_str().map(str::to_owned).ok_or(Reason::Document))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(Reason::Document),
    };
    Ok((kind, id, version, assets))
}

/// Every member but the sums and the signature pair must be listed with its hash, and every
/// listed name must be a member.
fn listed(members: &BTreeMap<String, Vec<u8>>) -> Result<(), Reason> {
    let text = members.get(SUMS).ok_or(Reason::Missing)?;
    let text = std::str::from_utf8(text).map_err(|_| Reason::Sums)?;
    let sums = Sums::parse(text).map_err(|_| Reason::Sums)?;
    let signed = |n: &str| ![SUMS, PUBLIC_KEY, SIGNATURE].contains(&n);
    for (name, bytes) in members.iter().filter(|(n, _)| signed(n)) {
        let want = sums.get(name).ok_or(Reason::Unlisted)?;
        if sha256_hex(bytes) != want {
            return Err(Reason::Hash);
        }
    }
    if sums
        .iter()
        .any(|(n, _)| !signed(n) || !members.contains_key(n))
    {
        return Err(Reason::Unlisted);
    }
    Ok(())
}

fn signer(
    members: &BTreeMap<String, Vec<u8>>,
    id: &str,
    version: &str,
) -> Result<Option<Signer>, Reason> {
    let (key, sig) = match (members.get(PUBLIC_KEY), members.get(SIGNATURE)) {
        (None, None) => return Ok(None),
        (Some(k), Some(s)) => (k, s),
        _ => return Err(Reason::HalfSigned),
    };
    let key_text = std::str::from_utf8(key).map_err(|_| Reason::Key)?;
    let key = PublicKey::parse(key_text).map_err(|_| Reason::Key)?;
    let sig = std::str::from_utf8(sig).map_err(|_| Reason::Signature)?;
    let trusted = minisign::verify(&key, sig, &members[SUMS]).map_err(|_| Reason::Signature)?;
    if trusted_field(&trusted, "package") != Some(id)
        || trusted_field(&trusted, "version") != Some(version)
    {
        return Err(Reason::Comment);
    }
    Ok(Some(Signer {
        key_id: key_id_hex(&key.key_id),
        public_key: key_text.to_owned(),
    }))
}

/// Reads a package zip. Rules in order: the container (`zip::read`), member names, the sums,
/// the document, its files, the signature.
///
/// # Errors
/// The first [`Reason`] the zip breaks.
pub fn read(data: &[u8]) -> Result<Package, Reason> {
    let mut members = BTreeMap::new();
    for (name, bytes) in zip::read(data)? {
        let known = [DOCUMENT, SUMS, PUBLIC_KEY, SIGNATURE].contains(&name.as_str());
        if !known && !is_lower_hex(&name, 64) {
            return Err(Reason::Name);
        }
        if members.insert(name, bytes).is_some() {
            return Err(Reason::Duplicate);
        }
    }
    listed(&members)?;
    let doc = members.get(DOCUMENT).ok_or(Reason::Missing)?;
    let (kind, id, version, assets) = document(doc)?;
    let mut files = BTreeMap::new();
    for (name, bytes) in members.iter().filter(|(n, _)| is_lower_hex(n, 64)) {
        if sha256_hex(bytes) != *name {
            return Err(Reason::Hash);
        }
        if !assets.contains(name) {
            return Err(Reason::AssetExtra);
        }
        files.insert(name.clone(), bytes.clone());
    }
    if assets.iter().any(|a| !files.contains_key(a)) {
        return Err(Reason::AssetMissing);
    }
    let signer = signer(&members, &id, &version)?;
    Ok(Package {
        document: members[DOCUMENT].clone(),
        kind,
        id,
        version,
        files,
        signer,
    })
}
