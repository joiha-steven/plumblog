//! The same-origin rule of edit, delete and forget: exact origin, no prefix or scheme tricks.

use super::origin_ok;

const SITE: &str = "https://blog.example";

#[test]
fn only_the_exact_origin_passes() {
    assert!(origin_ok(SITE, Some(SITE), None));
    for bad in [
        "http://blog.example",
        "https://blog.example:8443",
        "https://blog.example.evil.example",
        "https://sub.blog.example",
        "https://evil.example",
        "HTTPS://blog.example",
        "",
    ] {
        assert!(!origin_ok(SITE, Some(bad), None), "{bad}");
        assert!(!origin_ok(SITE, Some(bad), Some("same-site")), "{bad}");
        assert!(!origin_ok(SITE, Some(bad), Some("cross-site")), "{bad}");
    }
}

#[test]
fn without_origin_only_same_origin_passes() {
    assert!(origin_ok(SITE, None, Some("same-origin")));
    for f in [None, Some("same-site"), Some("cross-site"), Some("none")] {
        assert!(!origin_ok(SITE, None, f), "{f:?}");
    }
}

#[test]
fn a_null_origin_needs_same_origin() {
    assert!(origin_ok(SITE, Some("null"), Some("same-origin")));
    assert!(!origin_ok(SITE, Some("null"), None));
    assert!(!origin_ok(SITE, Some("null"), Some("same-site")));
    // Same-origin does not excuse a real foreign origin.
    assert!(!origin_ok(
        SITE,
        Some("https://evil.example"),
        Some("same-origin")
    ));
}
