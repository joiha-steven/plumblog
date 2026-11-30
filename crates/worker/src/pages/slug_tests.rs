//! Slugs of any script (issue #245): matched decoded, linked percent-encoded, redirected by
//! the encoded path. Over the in-memory store; tools/worker-test/unicode-slugs.test.mjs runs
//! the same over real HTTP and D1.

use super::redirect_tests::{get, save, site};
use super::routes::{Route, canonical, comment_form, parse};
use super::tests_support::run;
use plumblog_model::ErrorCode;
use plumblog_store::{PostStore, RedirectStore};

const JA: &str = "/ja/%E6%97%A5%E6%9C%AC%E8%AA%9E";

#[test]
fn an_encoded_slug_routes_decoded_in_either_hex_case() {
    let post = |lang: Option<&str>, slug: &str| Route::Post {
        lang: lang.map(str::to_owned),
        slug: slug.to_owned(),
    };
    assert_eq!(parse(JA), post(Some("ja"), "\u{65e5}\u{672c}\u{8a9e}"));
    assert_eq!(
        parse(&JA.to_lowercase()),
        post(Some("ja"), "\u{65e5}\u{672c}\u{8a9e}")
    );
    assert_eq!(
        parse("/ja/\u{65e5}\u{672c}\u{8a9e}"),
        post(Some("ja"), "\u{65e5}\u{672c}\u{8a9e}")
    );
    assert_eq!(
        parse("/tag/%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82"),
        Route::Tag {
            lang: None,
            slug: "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}".to_owned(),
            page: 1
        }
    );
    assert_eq!(
        comment_form(&format!("{JA}/comments")),
        Some((Some("ja".to_owned()), "\u{65e5}\u{672c}\u{8a9e}".to_owned()))
    );
    // ASCII routes are as before, slugs stored under the old rule included.
    assert_eq!(parse("/hello-world"), post(None, "hello-world"));
    assert_eq!(parse("/vi/a--b"), post(Some("vi"), "a--b"));
    assert_eq!(comment_form("/a/comments"), Some((None, "a".to_owned())));
}

#[test]
fn another_spelling_of_an_encoded_path_redirects_to_the_upper_hex_one() {
    let lower = JA.to_lowercase();
    let mixed = "/ja/%e6%97%A5%E6%9c%ac%E8%AA%9e";
    for spelling in [lower.as_str(), mixed, "/ja/\u{65e5}\u{672c}\u{8a9e}"] {
        assert_eq!(canonical(spelling).as_deref(), Some(JA), "{spelling}");
    }
    for (spelling, to) in [
        (
            "/tag/%d0%bf%d1%80%d0%b8%d0%b2%d0%b5%d1%82",
            "/tag/%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82",
        ),
        ("/series/%e6%97%a5", "/series/%E6%97%A5"),
        ("/author/%e6%97%a5/page/2", "/author/%E6%97%A5/page/2"),
        // One hop, not two: the trailing slash goes too.
        ("/ja/%e6%97%a5/", "/ja/%E6%97%A5"),
    ] {
        assert_eq!(canonical(spelling).as_deref(), Some(to), "{spelling}");
    }
    // Already canonical: the upper-hex form, and every ASCII path.
    for path in [JA, "/", "/hello-world", "/vi/a--b", "/tag/x/page/2", "/ja/"] {
        assert_eq!(canonical(path), None, "{path}");
    }
    // No page however spelled stays a 404, never a redirect.
    for bad in [
        "/ja/%2f",
        "/ja/a%2fb",
        "/%2e%2e",
        "/%41",
        "/%74ag/a",
        "/ja/%e6%97",
        "/a//%e6",
    ] {
        assert_eq!(canonical(bad), None, "{bad}");
    }
}

#[test]
fn a_bad_encoding_is_no_page() {
    for bad in [
        "/ja/%2F",
        "/ja/a%2fb",
        "/ja/%5C",
        "/%2e%2e",
        "/ja/%E6%97",
        "/ja/%FF",
        "/ja/%E6%97%A5%",
        "/%74ag/a",
        // NFD `\u{e9}`: one word has one URL, the NFC one.
        "/ja/e%CC%81",
        "/ja/%D0%9F",
    ] {
        assert_eq!(parse(bad), Route::NotFound, "{bad}");
    }
    assert_eq!(comment_form("/ja/%2F/comments"), None);
    let db = site();
    for bad in ["/ja/%E6%97", "/ja/a%2Fb", "/%FF"] {
        assert_eq!(get(&db, bad).0, 404, "{bad}");
    }
}

#[test]
fn a_unicode_post_is_served_and_linked_encoded() {
    let db = site();
    save(&db, None, "ja", "\u{65e5}\u{672c}\u{8a9e}");
    let (status, body) = get(&db, JA);
    assert_eq!(status, 200);
    let canonical = format!("<link rel=\"canonical\" href=\"https://blog.test{JA}\"");
    assert!(body.contains(&canonical), "{body}");
    // The lowercase spelling is the same page with the same canonical.
    let (status, body) = get(&db, &JA.to_lowercase());
    assert_eq!(status, 200);
    assert!(body.contains(&canonical), "{body}");
    for path in ["/ja/feed.xml", "/ja/feed.json", "/sitemap.xml"] {
        let (status, body) = get(&db, path);
        assert_eq!(status, 200, "{path}");
        assert!(
            body.contains(&format!("https://blog.test{JA}")),
            "{path}: {body}"
        );
        assert!(
            !body.contains("/ja/\u{65e5}\u{672c}\u{8a9e}"),
            "{path}: {body}"
        );
    }
}

#[test]
fn a_renamed_unicode_post_redirects_to_the_encoded_url() {
    let db = site();
    let id = save(&db, None, "ja", "\u{65e5}\u{672c}\u{8a9e}");
    save(&db, Some(id), "ja", "\u{8a9e}");
    assert_eq!(get(&db, JA), (301, "/ja/%E8%AA%9E".to_owned()));
    assert_eq!(
        get(&db, &JA.to_lowercase()),
        (301, "/ja/%E8%AA%9E".to_owned())
    );
    assert_eq!(get(&db, "/ja/%E8%AA%9E").0, 200);
}

#[test]
fn an_owner_redirect_cannot_hide_a_live_unicode_post() {
    let db = site();
    save(&db, None, "ja", "\u{65e5}\u{672c}\u{8a9e}");
    for from in ["/ja/\u{65e5}\u{672c}\u{8a9e}", JA] {
        let e = run_err(db.put_redirect(from, "/x", 1));
        assert_eq!(e.code, ErrorCode::RedirectFromLive, "{from}");
    }
}

#[test]
fn a_unicode_path_published_again_drops_the_redirect_away_from_it() {
    let db = site();
    let a = save(&db, None, "ja", "\u{65e5}\u{672c}\u{8a9e}");
    save(&db, Some(a), "ja", "b");
    assert_eq!(get(&db, JA), (301, "/ja/b".to_owned()));
    // A new post takes the path: the row away from it goes, so trashing the new post later
    // leaves a 404, not a jump to the other post.
    let c = save(&db, None, "ja", "\u{65e5}\u{672c}\u{8a9e}");
    let rows = run(db.list_redirects()).unwrap();
    assert!(rows.iter().all(|r| r.from_path != JA), "{rows:?}");
    run(db.trash_post(c, 2_000)).unwrap();
    assert_eq!(get(&db, JA).0, 404);
}

fn run_err<T: std::fmt::Debug>(
    f: impl std::future::Future<Output = plumblog_model::Result<T>>,
) -> plumblog_model::Error {
    run(f).unwrap_err()
}
