//! What a plumblog release is made of, checked without I/O (docs/ARCHITECTURE.md, Release).
//! Used by `blog` and the release workflow. The Worker does not link it (+50 KB of wasm): it
//! runs the JS twin, `crates/worker/js/update-*.mjs`, held to these rules by the shared
//! fixtures in `fixtures/` (decision 2026-12-07-update-js).
//!
//! - [`minisign`] parses the release key and `.minisig` files; the caller's Ed25519 verifies.
//! - [`sums`] parses `SHA256SUMS`.
//! - [`pack`] builds and checks the update pack (`plumblog-update-vX.Y.Z.json` and `.blob`).
//! - [`sql`] splits a migration file into statements for `D1.batch`.
//! - [`update`] holds the admin updater's decisions.

pub mod base64;
pub mod minisign;
pub mod pack;
pub mod sql;
pub mod sums;
pub mod update;

use std::fmt;

/// `X.Y.Z`, numbers only: it becomes part of URLs and paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// `X.Y.Z` or `vX.Y.Z`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.strip_prefix('v').unwrap_or(s);
        let mut it = s.split('.').map(|p| {
            (!p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
                .then(|| p.parse().ok())
                .flatten()
        });
        let v = Self(it.next()??, it.next()??, it.next()??);
        it.next().is_none().then_some(v)
    }

    /// The release tag, `vX.Y.Z`.
    #[must_use]
    pub fn tag(self) -> String {
        format!("v{self}")
    }

    /// The workspace version this crate (and every crate of the release) was built as.
    ///
    /// # Panics
    /// Never for a workspace version of the form `X.Y.Z` (a test checks).
    #[must_use]
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("workspace version is X.Y.Z")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Lowercase hex SHA-256.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    plumblog_auth::base64url::hex(&plumblog_auth::sha256::sha256(data))
}

/// `len` characters of lowercase hex.
#[must_use]
pub fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_strictly_and_order() {
        assert_eq!(Version::parse("v1.2.3"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("0.10.0"), Some(Version(0, 10, 0)));
        for bad in [
            "",
            "v",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1..3",
            "1.2.3-rc1",
            "../1.2.3",
            "+1.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version(0, 10, 0) > Version(0, 9, 9));
        assert_eq!(Version(1, 2, 3).tag(), "v1.2.3");
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn lower_hex_only() {
        assert!(is_lower_hex("0a", 2));
        assert!(!is_lower_hex("0A", 2));
        assert!(!is_lower_hex("0a", 3));
        assert!(!is_lower_hex("0g", 2));
    }
}
