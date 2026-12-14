//! The one rule for the `site_icon` and `site_image` settings: the API refuses a value that
//! fails it, and the reader ignores a stored one that fails it. The admin mirrors it in
//! `web/admin/src/settings-image.ts`; `tests/site-image-cases.json` is run by both.

/// Longest value, in bytes: a URL longer than this is not a link anyone made on purpose.
pub const SITE_IMAGE_MAX: usize = 2048;

/// Whether `v` (already trimmed) is a `/media/...` path or an absolute https URL that is safe
/// to print in an attribute and cannot leave the site: no `..`, no `%` escapes in a site path
/// (`%2e%2e` would walk out of /media/ once decoded), no control or whitespace characters,
/// no quote, angle bracket or backslash. Empty is not valid here: unset is a delete.
#[must_use]
pub fn site_image_ok(v: &str) -> bool {
    v.len() <= SITE_IMAGE_MAX
        && (v.starts_with("/media/") || v.starts_with("https://"))
        && !v.contains("..")
        && !(v.starts_with('/') && v.contains('%'))
        && !v
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "\"'<>\\".contains(c))
}

/// A full address of this site's own media (`origin` + `/media/...`) as that path, so it counts
/// as a use of the item, gets its size read and survives a change of domain. `None`: keep `v`.
#[must_use]
pub fn own_media_path<'a>(v: &'a str, origin: &str) -> Option<&'a str> {
    let origin = origin.trim_end_matches('/');
    let (head, path) = v.split_at_checked(origin.len())?;
    (!origin.is_empty() && head.eq_ignore_ascii_case(origin) && path.starts_with("/media/"))
        .then_some(path)
}

#[cfg(test)]
mod tests {
    use super::own_media_path;

    #[test]
    fn only_our_own_media_address_becomes_a_path() {
        let at = |v| own_media_path(v, "https://blog.test/");
        assert_eq!(
            at("https://blog.test/media/5/a.svg"),
            Some("/media/5/a.svg")
        );
        assert_eq!(
            at("HTTPS://Blog.Test/media/5/a.svg"),
            Some("/media/5/a.svg")
        );
        assert_eq!(at("https://blog.test.evil/media/5/a.svg"), None);
        assert_eq!(at("https://other.test/media/5/a.svg"), None);
        assert_eq!(at("https://blog.test/logo.svg"), None);
        assert_eq!(at("/media/5/a.svg"), None);
        assert_eq!(own_media_path("/media/5/a.svg", ""), None);
    }
}
