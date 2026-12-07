//! What the next `upload_assets` and `migrate` requests do.

use crate::pack::{Asset, Index, Migration};
use std::collections::HashSet;

/// Cloudflare asked for a hash the index does not have: the session does not match this
/// release (another manifest), so the run stops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownHash(pub String);

/// One `upload_assets` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch<'a> {
    /// The files to send, in bucket order.
    pub files: Vec<&'a Asset>,
    /// The buckets still waiting after this request (store it in `Run::buckets`).
    pub rest: Vec<Vec<String>>,
    /// This request sends the last files: its reply carries the completion JWT.
    pub finishes: bool,
}

/// The manifest the assets upload session is opened with: `{path: {hash, size}}`.
#[must_use]
pub fn manifest(index: &Index) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for a in &index.assets.files {
        m.insert(
            a.path.clone(),
            serde_json::json!({"hash": a.hash, "size": a.size}),
        );
    }
    serde_json::json!({"manifest": m})
}

/// Checks the session's `buckets` against the index; returns how many files they hold
/// (`detail.files_total`). Zero: nothing to upload, and the session JWT is the completion
/// JWT (as `blog deploy`).
///
/// # Errors
/// [`UnknownHash`].
pub fn check_buckets(index: &Index, buckets: &[Vec<String>]) -> Result<u64, UnknownHash> {
    let known: HashSet<&str> = index.assets.files.iter().map(|a| a.hash.as_str()).collect();
    let mut n = 0u64;
    for h in buckets.iter().flatten() {
        if !known.contains(h.as_str()) {
            return Err(UnknownHash(h.clone()));
        }
        n += 1;
    }
    Ok(n)
}

/// The next request from the first non-empty bucket: at most `max_files` of its files
/// (`None`: the whole bucket, paid plan; the free plan sends 5, [`super::FREE_BATCH_FILES`];
/// 0 counts as 1).
/// A request never mixes two buckets; a bucket may take several requests (the drill showed
/// Cloudflare accepts a split bucket and sends the completion JWT with its last part).
///
/// # Errors
/// [`UnknownHash`].
pub fn plan_batch<'a>(
    index: &'a Index,
    buckets: &[Vec<String>],
    max_files: Option<usize>,
) -> Result<Batch<'a>, UnknownHash> {
    let mut rest: Vec<Vec<String>> = buckets.iter().filter(|b| !b.is_empty()).cloned().collect();
    let Some(first) = rest.first_mut() else {
        return Ok(Batch {
            files: Vec::new(),
            rest,
            finishes: true,
        });
    };
    let take = max_files.map_or(first.len(), |m| m.max(1)).min(first.len());
    let hashes: Vec<String> = first.drain(..take).collect();
    if first.is_empty() {
        rest.remove(0);
    }
    let mut files = Vec::with_capacity(hashes.len());
    for h in hashes {
        let a = index
            .assets
            .files
            .iter()
            .find(|a| a.hash == h)
            .ok_or(UnknownHash(h))?;
        files.push(a);
    }
    Ok(Batch {
        files,
        finishes: rest.is_empty(),
        rest,
    })
}

/// The migrations of `index` not in `applied` (names from `d1_migrations`), in file order.
/// A name in `applied` that the index lacks is fine (a site with a migration this release
/// no longer ships); nothing applied is ever run again.
#[must_use]
pub fn pending<'a>(index: &'a Index, applied: &[String]) -> Vec<&'a Migration> {
    index
        .migrations
        .iter()
        .filter(|m| !applied.contains(&m.name))
        .collect()
}

/// The next migration to run, if any ([`pending`]'s first).
#[must_use]
pub fn next_migration<'a>(index: &'a Index, applied: &[String]) -> Option<&'a Migration> {
    pending(index, applied).into_iter().next()
}

/// The row each migration batch ends with, bound to the file name (as `blog`'s
/// `migrations::apply` and wrangler write it), so the file and its record land together:
/// D1 runs a batch as one transaction.
pub const RECORD_SQL: &str = "INSERT INTO \"d1_migrations\" (name) values (?)";
