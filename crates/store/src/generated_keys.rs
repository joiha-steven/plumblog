//! Keys the Worker makes for itself when a Worker secret it needs is missing: a site installed
//! with the Deploy to Cloudflare button never ran `blog setup`, which puts them
//! (docs/decisions/2026-12-08-first-run-setup.md). Table `generated_keys` (migration 0035).
//! No route, MCP tool, export or backup reads these rows: only the Worker's key lookups, and
//! `blog deploy`, which turns them into real Worker secrets and deletes them.

use plumblog_model::Result;

/// The Worker secrets a row may stand in for; the table's CHECK allows only these names.
pub const GENERATED_KEY_NAMES: &[&str] = &["WEBHOOK_KEY", "LIMIT_KEY"];

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait GeneratedKeyStore {
    /// The stored key `name`, if any. One read. `InvalidInput` for a name not in
    /// [`GENERATED_KEY_NAMES`].
    async fn generated_key(&self, name: &str) -> Result<Option<String>>;
    /// Stores `value` under `name` unless a key is already there, and returns the stored one,
    /// in one atomic write: of two first requests racing, both get the key that won. Never
    /// overwrites. `InvalidInput` for a name not in [`GENERATED_KEY_NAMES`] or an empty value.
    async fn ensure_generated_key(&self, name: &str, value: &str, now: i64) -> Result<String>;
}

/// `InvalidInput` unless `name` may be stored and `value` is not empty: both stores refuse
/// the same way before touching anything.
///
/// # Errors
/// As above.
pub fn check_generated_key(name: &str, value: Option<&str>) -> Result<()> {
    use plumblog_model::{Error, ErrorCode};
    if !GENERATED_KEY_NAMES.contains(&name) {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            format!("generated key {name:?} is not one the Worker makes"),
        ));
    }
    if value.is_some_and(str::is_empty) {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "a generated key cannot be empty",
        ));
    }
    Ok(())
}
