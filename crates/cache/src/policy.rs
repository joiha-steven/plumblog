//! What a reader response says about caching, and when a conditional request gets a 304.

use alloc::{format, string::String};

/// `Cache-Control` of a cacheable page: browsers revalidate on every visit (a cheap 304);
/// the edge copy lives until the content version changes the key.
pub const PAGE_CACHE_CONTROL: &str = "public, max-age=0, must-revalidate, s-maxage=31536000";

/// A cacheable search page. No validator, so browsers refetch as before. The key holds the
/// content version, so a day only bounds how long the edge keeps queries nobody repeats.
pub const SEARCH_CACHE_CONTROL: &str = "public, max-age=0, must-revalidate, s-maxage=86400";

/// The icon and the manifest are re-requested by browsers far more often than they change, and
/// a revalidation costs a content-version read: they stay fresh for 5 minutes, so an icon or
/// title change shows within that time. The edge copy and the `ETag` are as for pages.
pub const FILE_CACHE_CONTROL: &str = "public, max-age=300, s-maxage=31536000";

/// Browser freshness of a PNG icon whose object carries other inputs than its row: short, so the
/// redraw the next Settings visit makes shows within a minute.
pub const CROSSED_ICON_CACHE: &str = "public, max-age=60";

/// Header that keeps a stored copy's intended `Cache-Control`. Cloudflare answers Cache API
/// matches with the zone's Browser Cache TTL in `Cache-Control` (4 h on the demo, so readers
/// kept stale posts), so a hit restores this value and drops the header. entry.mjs does the
/// same for the copies and hits it handles.
pub const INTENDED: &str = "x-plumblog-cache-control";

/// `(etag and edge copy allowed, cache-control)` for a rendered page.
#[must_use]
pub fn cache_policy(status: u16, cacheable: bool) -> (bool, &'static str) {
    if status == 200 && cacheable {
        (true, PAGE_CACHE_CONTROL)
    } else {
        // 404s: random URLs must not fill the cache. Not cacheable: a page built after a
        // failed store read would otherwise stay wrong until the next content write.
        (false, "no-store")
    }
}

/// [`cache_policy`], with the longer browser freshness of the icon and the manifest
/// (`file`: the answer is one of those).
#[must_use]
pub fn policy_for(file: bool, status: u16, cacheable: bool) -> (bool, &'static str) {
    let (store, control) = cache_policy(status, cacheable);
    (
        store,
        if store && file {
            FILE_CACHE_CONTROL
        } else {
            control
        },
    )
}

/// `Cache-Control` of a redirect answer: the versioned page policy for a deterministic 301
/// (browsers revalidate; the edge keeps it only if the target exists), an hour for a stored
/// row's 301 and the favicon's 302.
#[must_use]
pub fn redirect_cache_control(short: bool) -> &'static str {
    if short {
        "public, max-age=3600"
    } else {
        cache_policy(200, true).1
    }
}

/// The `ETag` of the pages of one content version, theme, engine build and deployed Worker
/// version (`deploy_id`: none when the binding is missing): the same inputs mean the same bytes,
/// so browsers may revalidate. The deploy id is in it because a deploy changes templates and the
/// asset stamps in the theme's paths with no content edit: a browser holding the old page must get the new one
/// (the cache keys carry the id for the same reason). Weak (`W/`): Cloudflare drops a strong `ETag`
/// from any HTML it rewrites and weakens it on compression, but keeps a weak one; the match is
/// weak either way.
#[must_use]
pub fn etag(
    version: u64,
    theme_tag: &str,
    engine_version: &str,
    deploy_id: Option<&str>,
) -> String {
    match deploy_id {
        Some(id) => format!("W/\"{version}{theme_tag}-{engine_version}-{id}\""),
        None => format!("W/\"{version}{theme_tag}-{engine_version}\""),
    }
}

/// Whether an `If-None-Match` header names `etag` (RFC 9110 weak comparison: a listed tag, `W/`
/// prefix ignored). Not `*`: the tag names the site's state, not a path, so `*` would match a
/// path that does not exist and answer 304 where a 404 belongs; browsers never send it on a GET.
/// Cloudflare weakens a strong `ETag` when it compresses the answer, so browsers send `W/"..."`
/// back; matching only the exact string gave a full 200 every time.
#[must_use]
pub fn etag_matches(header: Option<&str>, etag: &str) -> bool {
    header.is_some_and(|h| h.split(',').any(|t| bare_eq(t.trim(), etag)))
}

fn bare_eq(a: &str, b: &str) -> bool {
    a.strip_prefix("W/").unwrap_or(a) == b.strip_prefix("W/").unwrap_or(b)
}
