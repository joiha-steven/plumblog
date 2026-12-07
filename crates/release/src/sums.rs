//! `SHA256SUMS` as `scripts/package-release` writes it: one `<64 lowercase hex>  <name>` line
//! per release file (sha256sum's text mode). Strict, because it is the signed list every
//! other file is trusted through: one spelling per line, flat names, no name twice.

use crate::is_lower_hex;

/// Largest `SHA256SUMS` accepted; a release has about ten lines.
pub const MAX_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sums {
    /// `(name, sha256)` in file order.
    entries: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SumsError {
    TooLarge,
    Empty,
    /// Line (1-based) is not `<hash>  <name>`.
    BadLine(usize),
    /// Line's hash is not 64 lowercase hex characters.
    BadHash(usize),
    /// Line's name is not a safe flat file name.
    UnsafeName(usize),
    Duplicate(String),
}

/// A release file name: ASCII letters, digits, `.`, `_`, `-`; not starting with `.`.
#[must_use]
pub fn is_safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl Sums {
    /// # Errors
    /// [`SumsError`].
    pub fn parse(text: &str) -> Result<Self, SumsError> {
        if text.len() > MAX_BYTES {
            return Err(SumsError::TooLarge);
        }
        let mut entries: Vec<(String, String)> = Vec::new();
        for (i, line) in text.split_terminator('\n').enumerate() {
            let n = i + 1;
            let (hash, name) = line.split_once("  ").ok_or(SumsError::BadLine(n))?;
            if !is_lower_hex(hash, 64) {
                return Err(SumsError::BadHash(n));
            }
            if !is_safe_name(name) {
                return Err(SumsError::UnsafeName(n));
            }
            if entries.iter().any(|(e, _)| e == name) {
                return Err(SumsError::Duplicate(name.into()));
            }
            entries.push((name.into(), hash.into()));
        }
        if entries.is_empty() {
            return Err(SumsError::Empty);
        }
        Ok(Self { entries })
    }

    /// The SHA-256 listed for `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, h)| h.as_str())
    }

    /// `(name, sha256)` in file order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(n, h)| (n.as_str(), h.as_str()))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(c: char) -> String {
        c.to_string().repeat(64)
    }

    #[test]
    fn parses_and_looks_up() {
        let text = format!(
            "{}  plumblog-bundle-v0.1.2.tar.gz\n{}  blog-v0.1.2-x86_64-pc-windows-msvc.zip\n",
            h('a'),
            h('b')
        );
        let s = Sums::parse(&text).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(
            s.get("plumblog-bundle-v0.1.2.tar.gz"),
            Some(h('a').as_str())
        );
        assert_eq!(s.get("plumblog-bundle-v0.1.2.tar"), None);
        assert_eq!(
            s.iter().nth(1).unwrap().0,
            "blog-v0.1.2-x86_64-pc-windows-msvc.zip"
        );
        // No final newline is still one line.
        assert!(Sums::parse(&format!("{}  a", h('a'))).is_ok());
    }

    #[test]
    fn refuses_anything_loose() {
        let a = h('a');
        let e = |t: &str| Sums::parse(t).unwrap_err();
        assert_eq!(e(""), SumsError::Empty);
        assert_eq!(e(&format!("{a} x\n")), SumsError::BadLine(1));
        assert_eq!(e(&format!("{a}  x\n\n")), SumsError::BadLine(2));
        assert_eq!(e(&format!("{a}  x\nbad line\n")), SumsError::BadLine(2));
        assert_eq!(e(&format!("{}  x\n", h('A'))), SumsError::BadHash(1));
        assert_eq!(e(&format!("{}  x\n", &a[1..])), SumsError::BadHash(1));
        assert_eq!(e(&format!("{a} *x\n")), SumsError::BadLine(1));
        for name in ["../x", "a/b", ".hidden", "x\r", " x", "a b", "a\\b", ""] {
            assert_eq!(
                e(&format!("{a}  {name}\n")),
                SumsError::UnsafeName(1),
                "{name:?}"
            );
        }
        assert_eq!(
            e(&format!("{a}  x\n{}  x\n", h('b'))),
            SumsError::Duplicate("x".into())
        );
        assert_eq!(e(&"x".repeat(MAX_BYTES + 1)), SumsError::TooLarge);
    }
}
