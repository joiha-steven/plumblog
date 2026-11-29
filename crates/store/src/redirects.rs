//! Old URL -> new URL (`redirects`).

use plumblog_model::Result;

/// A row of `redirects`. Paths start with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redirect {
    pub from_path: String,
    pub to_path: String,
    pub created_at: i64,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait RedirectStore {
    /// The target of `path`, if redirected.
    async fn find_redirect(&self, path: &str) -> Result<Option<String>>;
    /// The target of `first`, else of `second`, in one lookup (the reader's 404 path: a
    /// root URL is stored with or without its language prefix).
    async fn find_redirect_either(&self, first: &str, second: &str) -> Result<Option<String>>;
    /// `InvalidInput` if `from == to`. Upserts `from -> to` (`created_at = now`), rewrites
    /// every redirect that pointed to `from` to point to `to` (no chains) and deletes the
    /// redirect from `to`, if any (no loops). One atomic write; bumps the content version
    /// (reader responses depend on redirects).
    async fn put_redirect(&self, from: &str, to: &str, now: i64) -> Result<()>;
    /// Absent path is Ok and does not bump; otherwise bumps the content version.
    async fn delete_redirect(&self, from: &str) -> Result<()>;
    /// Ordered by `from_path`.
    async fn list_redirects(&self) -> Result<Vec<Redirect>>;
}

/// A path as redirects store and match it, so the reader's two spellings of one URL meet:
/// no trailing slash, non-ASCII bytes percent-encoded the way requests arrive (uppercase hex),
/// and `/<default lang>/<slug>` as `/<slug>`, where the reader serves the default language.
#[must_use]
pub fn canonical_path(default_lang: &str, path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            out.push('%');
            out.push(char::from(bytes[i + 1].to_ascii_uppercase()));
            out.push(char::from(bytes[i + 2].to_ascii_uppercase()));
            i += 3;
        } else if b >= 0x80 {
            out.push('%');
            out.push(char::from(b"0123456789ABCDEF"[usize::from(b >> 4)]));
            out.push(char::from(b"0123456789ABCDEF"[usize::from(b & 15)]));
            i += 1;
        } else {
            out.push(char::from(b));
            i += 1;
        }
    }
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    match out
        .strip_prefix('/')
        .and_then(|r| r.strip_prefix(default_lang))
        .and_then(|r| r.strip_prefix('/'))
    {
        Some(slug) if !slug.is_empty() && !slug.contains('/') => format!("/{slug}"),
        _ => out,
    }
}

/// The other spelling the reader also matches, for rows written before paths were canonical
/// (`/<default lang>/<slug>`); the path itself when it has none.
#[must_use]
pub fn legacy_path(default_lang: &str, canonical: &str) -> String {
    match canonical.strip_prefix('/') {
        Some(slug) if !slug.is_empty() && !slug.contains('/') => format!("/{default_lang}/{slug}"),
        _ => canonical.to_owned(),
    }
}

/// The default language from the stored `site_lang` JSON (`"vi"`), as the reader reads it.
#[must_use]
pub fn default_lang(value_json: Option<&str>) -> String {
    value_json
        .and_then(|v| v.strip_prefix('"')?.strip_suffix('"'))
        .filter(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))
        .map_or_else(|| "en".to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::{canonical_path, default_lang, legacy_path};

    #[test]
    fn paths_meet_in_the_form_the_reader_serves() {
        let c = |p| canonical_path("en", p);
        assert_eq!(c("/en/a"), "/a");
        assert_eq!(c("/a"), "/a");
        assert_eq!(c("/vi/a"), "/vi/a");
        assert_eq!(c("/en/a/b"), "/en/a/b");
        assert_eq!(c("/old/"), "/old");
        assert_eq!(c("/"), "/");
        assert_eq!(c("/b\u{e0}i"), "/b%C3%A0i");
        assert_eq!(c("/c%c3%a0"), "/c%C3%A0");
        assert_eq!(c("/100%"), "/100%");
        assert_eq!(c("/enigma"), "/enigma");
        assert_eq!(legacy_path("en", "/a"), "/en/a");
        assert_eq!(legacy_path("en", "/vi/a"), "/vi/a");
    }

    #[test]
    fn the_default_language_reads_like_the_reader() {
        assert_eq!(default_lang(Some("\"vi\"")), "vi");
        assert_eq!(default_lang(Some("42")), "en");
        assert_eq!(default_lang(None), "en");
    }
}
