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
