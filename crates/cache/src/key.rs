//! Names of cached pages: in the Cache API ([`key`]) and in the R2 page store ([`store_key`]).

use alloc::{format, string::String};

/// Internal URL that names a cached page; never served. The query string is left out so
/// `?x=1` variants cannot multiply entries. `version_id` (the deployed Worker version) is
/// there because deploys do not bump the content version: without it every data centre kept
/// serving the old engine's or theme's pages until content changed. Without the binding (an
/// older config) the key has no id, so the cache still works. entry.mjs builds the same string.
#[must_use]
pub fn key(
    origin: &str,
    version_id: Option<&str>,
    version: u64,
    theme_tag: &str,
    path: &str,
) -> String {
    match version_id {
        Some(id) => format!("{origin}/__page/{id}/v{version}{theme_tag}{path}"),
        None => format!("{origin}/__page/v{version}{theme_tag}{path}"),
    }
}

/// Largest page body copied to R2. Reader pages are tens of KiB; one near 1 MiB is far past
/// the 5,000-word render budget, and every miss would copy it out of wasm and upload it on a
/// cold isolate's CPU. Bigger pages still go to the Cache API.
pub const MAX_STORED_PAGE: usize = 1024 * 1024;
/// R2's key limit, in bytes: a longer key is skipped rather than failing and logging.
pub const MAX_R2_KEY: usize = 1024;

/// Name of a rendered page in R2 (bucket `MEDIA`, prefix `pages/`, which backups never copy).
/// No origin: R2 is global and pages never depend on the request's host. `version_id` (the
/// deployed Worker version) is there because deploys do not bump the content version, and a
/// new engine or theme must not serve the old one's pages. entry.mjs builds the same string;
/// tools/worker-test/r2pages.test.mjs pins the two together.
#[must_use]
pub fn store_key(version_id: &str, version: u64, theme_tag: &str, path: &str) -> String {
    format!("pages/{version_id}/v{version}{theme_tag}{path}")
}

/// The marker of version id `id` in R2: written once, when the first page of that id is
/// stored, so its upload time is when that version first served (the cron keeps the newest
/// versions by it). `.` sorts before `v`, so it comes first when the id's keys are listed.
#[must_use]
pub fn seen_key(id: &str) -> String {
    format!("pages/{id}/.seen")
}

/// Whether a page the Cache API keeps may also go to R2. GET only: a HEAD has no body to
/// store. No credentials: reader pages ignore them today, and this keeps any page that ever
/// varies by viewer out of a store shared by every reader.
#[must_use]
pub fn may_store(get: bool, credentials: bool, body_len: usize, key: &str, limit: usize) -> bool {
    get && !credentials && body_len <= limit && key.len() <= MAX_R2_KEY
}
