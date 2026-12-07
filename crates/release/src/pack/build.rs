//! [`build`]: the index and blob from a release's parts.

use super::{Asset, Assets, Blob, FORMAT, Index, MIN_FROM, Migration, Module, Worker};
use super::{asset_hash_base64, blob_name};
use crate::{Version, base64, sha256_hex};

/// What a pack is built from, in any order.
#[derive(Clone, Debug, Default)]
pub struct Parts {
    pub version: String,
    pub commit: String,
    pub compatibility_date: String,
    pub main_module: String,
    /// `(name, content type, bytes)`.
    pub modules: Vec<(String, String, Vec<u8>)>,
    /// `(file name, SQL)`.
    pub migrations: Vec<(String, Vec<u8>)>,
    pub headers: Option<String>,
    /// `(path, content type, bytes)`.
    pub assets: Vec<(String, String, Vec<u8>)>,
}

/// The index and blob for `parts`, with `min_from` = [`MIN_FROM`], or the version itself when
/// that is older: a pack of a release before the updater existed is only for drills and tests. Deterministic: parts are sorted, so the same parts give the same bytes. Not
/// validated: call [`Index::validate`].
///
/// # Panics
/// Never for parts under the size caps.
#[must_use]
pub fn build(mut parts: Parts) -> (Index, Vec<u8>) {
    parts.modules.sort_by(|a, b| a.0.cmp(&b.0));
    parts.migrations.sort_by(|a, b| a.0.cmp(&b.0));
    parts.assets.sort_by(|a, b| a.0.cmp(&b.0));
    let mut blob = Vec::new();
    let mut put = |bytes: &[u8]| {
        let offset = blob.len() as u64;
        blob.extend_from_slice(bytes);
        (offset, bytes.len() as u64)
    };
    let modules = parts
        .modules
        .iter()
        .map(|(name, ct, bytes)| {
            let (offset, length) = put(bytes);
            Module {
                name: name.clone(),
                content_type: ct.clone(),
                offset,
                length,
            }
        })
        .collect();
    let migrations = parts
        .migrations
        .iter()
        .map(|(name, sql)| {
            let (offset, length) = put(sql);
            Migration {
                name: name.clone(),
                offset,
                length,
            }
        })
        .collect();
    let files = parts
        .assets
        .iter()
        .map(|(path, ct, bytes)| {
            let b64 = base64::encode(bytes);
            let (offset, length) = put(b64.as_bytes());
            Asset {
                path: path.clone(),
                hash: asset_hash_base64(b64.as_bytes(), path),
                size: bytes.len() as u64,
                content_type: ct.clone(),
                offset,
                length,
            }
        })
        .collect();
    let min_from = match (Version::parse(&parts.version), Version::parse(MIN_FROM)) {
        (Some(v), Some(m)) if v < m => parts.version.clone(),
        _ => MIN_FROM.to_string(),
    };
    let index = Index {
        format: FORMAT,
        blob: Blob {
            name: Version::parse(&parts.version)
                .map(blob_name)
                .unwrap_or_default(),
            sha256: sha256_hex(&blob),
            size: blob.len() as u64,
        },
        version: parts.version,
        commit: parts.commit,
        min_from,
        worker: Worker {
            main_module: parts.main_module,
            compatibility_date: parts.compatibility_date,
            modules,
        },
        migrations,
        assets: Assets {
            headers: parts.headers,
            files,
        },
    };
    (index, blob)
}
