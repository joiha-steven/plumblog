//! The admin updater's I/O (issue #457; decision 2026-12-07-admin-update): GitHub, R2 and the
//! Cloudflare API. Every decision is `plumblog_release::update`'s; this module only fetches,
//! stores and calls.
//!
//! - [`config`]: production URLs and the built-in release key (test overrides only in
//!   `contract-tests` builds).
//! - [`fetch`]: timeouts, counted subrequests, allow-listed redirects, capped bodies.
//! - [`github`]: the latest release and its signed files, cached 15 minutes in R2.
//! - [`verify`]: `WebCrypto` Ed25519 over `SHA256SUMS.minisig`, then `gate`.
//! - [`cloudflare`]: calls about this Worker with the owner's token, scrubbed errors.
//! - [`state`]: `run.json` in R2.
//! - [`status`] and [`token`]: the `GET /api/v1/update` and `PUT /api/v1/update/token` work.
//!
//! Everything lives under `plumblog_release::update::STATE_PREFIX` in the MEDIA bucket. No
//! media listing or cleanup walks the whole bucket (each lists its own prefix), so these
//! objects are never taken for media.

pub mod cloudflare;
pub mod config;
pub mod fetch;
pub mod github;
pub mod state;
pub mod status;
pub mod token;
pub mod verify;

#[cfg(test)]
mod tests {
    use plumblog_release::update::STATE_PREFIX;

    /// The updater's objects never share a prefix with media, page or clean-up keys.
    #[test]
    fn state_prefix_is_its_own() {
        for other in [
            plumblog_model::api::MEDIA_CLEAN_PREFIX,
            plumblog_model::PLUGIN_ON_PREFIX,
        ] {
            assert!(!STATE_PREFIX.starts_with(other) && !other.starts_with(STATE_PREFIX));
        }
        assert!(super::github::cache_key().starts_with(STATE_PREFIX));
        assert!(super::state::run_key().starts_with(STATE_PREFIX));
    }
}
