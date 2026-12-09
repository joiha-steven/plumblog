//! Byte-exact strings, copied from what the Worker sent before the rules moved here. A change to
//! any of them changes every cached page's key or header on the next deploy: do it on purpose.

use plumblog_cache::*;

#[test]
fn keys_are_unchanged() {
    assert_eq!(
        key("https://b.test", Some("abc-1"), 7, "", "/a"),
        "https://b.test/__page/abc-1/v7/a"
    );
    assert_eq!(
        key("https://b.test", None, 7, "", "/a"),
        "https://b.test/__page/v7/a"
    );
    assert_eq!(
        key(
            "https://b.test",
            Some("abc-1"),
            7,
            "-t0123456789abcdef",
            "/tag/x"
        ),
        "https://b.test/__page/abc-1/v7-t0123456789abcdef/tag/x"
    );
    assert_eq!(
        store_key("abc-1", 7, "-t0123456789abcdef", "/a"),
        "pages/abc-1/v7-t0123456789abcdef/a"
    );
    assert_eq!(seen_key("abc-1"), "pages/abc-1/.seen");
}

#[test]
fn headers_are_unchanged() {
    assert_eq!(
        PAGE_CACHE_CONTROL,
        "public, max-age=0, must-revalidate, s-maxage=31536000"
    );
    assert_eq!(
        SEARCH_CACHE_CONTROL,
        "public, max-age=0, must-revalidate, s-maxage=86400"
    );
    assert_eq!(FILE_CACHE_CONTROL, "public, max-age=300, s-maxage=31536000");
    assert_eq!(CROSSED_ICON_CACHE, "public, max-age=60");
    assert_eq!(INTENDED, "x-plumblog-cache-control");
    assert_eq!(redirect_cache_control(true), "public, max-age=3600");
    assert_eq!(redirect_cache_control(false), PAGE_CACHE_CONTROL);
    assert_eq!(etag(2497, "", "0.1.1", None), "W/\"2497-0.1.1\"");
    assert_eq!(
        etag(2497, "-t0123456789abcdef", "0.1.1", None),
        "W/\"2497-t0123456789abcdef-0.1.1\""
    );
}

#[test]
fn a_deploy_changes_the_etag() {
    let e = |id| etag(7, "", "0.1.1", id);
    assert_eq!(e(Some("abc-1")), "W/\"7-0.1.1-abc-1\"");
    assert_ne!(
        e(Some("abc-1")),
        e(Some("abc-2")),
        "same content, new deploy: no 304"
    );
    assert_ne!(e(Some("abc-1")), e(None));
}

#[test]
fn who_may_be_stored() {
    assert_eq!(cache_policy(200, true), (true, PAGE_CACHE_CONTROL));
    assert_eq!(cache_policy(200, false), (false, "no-store"));
    assert_eq!(cache_policy(404, true), (false, "no-store"), "404s never");
    assert_eq!(cache_policy(301, true), (false, "no-store"));
    assert_eq!(policy_for(true, 200, true), (true, FILE_CACHE_CONTROL));
    assert_eq!(policy_for(true, 200, false), (false, "no-store"));
    assert_eq!(policy_for(false, 200, true), (true, PAGE_CACHE_CONTROL));
    let k = store_key("id", 1, "", "/a");
    assert!(may_store(true, false, MAX_STORED_PAGE, &k, MAX_STORED_PAGE));
    assert!(!may_store(false, false, 10, &k, MAX_STORED_PAGE), "HEAD");
    assert!(
        !may_store(true, true, 10, &k, MAX_STORED_PAGE),
        "credentials"
    );
    assert!(
        !may_store(true, false, MAX_STORED_PAGE + 1, &k, MAX_STORED_PAGE),
        "too big"
    );
    assert!(
        !may_store(
            true,
            false,
            10,
            &"x".repeat(MAX_R2_KEY + 1),
            MAX_STORED_PAGE
        ),
        "long key"
    );
}

#[test]
fn if_none_match_uses_weak_comparison() {
    let m = |h| etag_matches(h, "\"7-0.1\"");
    assert!(m(Some("\"7-0.1\"")));
    assert!(
        m(Some("W/\"7-0.1\"")),
        "Cloudflare weakens a compressed answer's tag"
    );
    assert!(m(Some("\"x\", W/\"7-0.1\"")));
    assert!(!m(Some("*")), "`*` would match any path, missing ones too");
    assert!(!m(Some("\"7-0.2\"")));
    assert!(!m(Some("")));
    assert!(!m(None));
}
