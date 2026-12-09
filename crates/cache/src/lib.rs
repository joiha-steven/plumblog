//! The cache rules of the reader site, with no I/O: which URL names a cached page (keys), what a
//! response may say about caching (policy: `Cache-Control`, `ETag`, who may be stored) and when
//! a conditional request is answered 304. The Worker keeps only the adapters that read and write
//! the Cache API, R2 and D1 (`crates/worker/src/pages/cache.rs`); `entry.mjs` repeats the key and
//! the tag match in JS, and `tools/worker-test/r2pages.test.mjs` pins the JS to these.
//!
//! The model: no purge. A page's key carries the deployed Worker version, the site's content
//! version and the theme tag, so any change makes every old entry unreachable.

#![no_std]

extern crate alloc;

mod key;
mod policy;

pub use key::{MAX_R2_KEY, MAX_STORED_PAGE, key, may_store, seen_key, store_key};
pub use policy::{
    CROSSED_ICON_CACHE, FILE_CACHE_CONTROL, INTENDED, PAGE_CACHE_CONTROL, SEARCH_CACHE_CONTROL,
    cache_policy, etag, etag_matches, policy_for, redirect_cache_control,
};
