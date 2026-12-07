//! Folder redirects answer reader 404s (#450), over the in-memory store and the `Db` that
//! reads D1. Over real HTTP: tools/worker-test/redirects.test.mjs.

use super::reader_db::REDIRECT_LOOKUPS;
use super::redirect_tests::{get, save, site};
use super::tests_support::run;
use plumblog_store::{FolderRedirectStore, RedirectStore};

fn lookups() -> usize {
    REDIRECT_LOOKUPS.with(std::cell::Cell::get)
}

#[test]
fn a_missing_page_under_a_folder_rule_keeps_the_rest_of_its_path() {
    let db = site();
    run(db.put_folder_redirect(None, "/category/", "/tag/*", 1)).unwrap();
    run(db.put_folder_redirect(None, "/shop/", "/", 1)).unwrap();
    assert_eq!(get(&db, "/category/news"), (301, "/tag/news".to_owned()));
    // A trailing slash first goes to the URL without it, as on every reader page.
    assert_eq!(
        get(&db, "/category/news/"),
        (301, "/category/news".to_owned())
    );
    assert_eq!(get(&db, "/category/a/b"), (301, "/tag/a/b".to_owned()));
    assert_eq!(get(&db, "/shop/cart/item-1"), (301, "/".to_owned()));
    // The folder itself is no page under it.
    assert_eq!(get(&db, "/category").0, 404);
}

#[test]
fn a_page_and_an_exact_row_come_before_a_folder_rule() {
    let db = site();
    save(&db, None, "vi", "cu");
    run(db.put_folder_redirect(None, "/vi/", "/", 1)).unwrap();
    run(db.put_redirect("/vi/old", "/vi/cu", 1)).unwrap();
    assert_eq!(get(&db, "/vi/cu").0, 200, "a live page is never redirected");
    assert_eq!(get(&db, "/vi/old"), (301, "/vi/cu".to_owned()));
    assert_eq!(get(&db, "/vi/gone"), (301, "/".to_owned()));
}

#[test]
fn the_deepest_rule_wins_with_one_lookup_and_no_second_check() {
    let db = site();
    run(db.put_folder_redirect(None, "/a/", "/b/*", 1)).unwrap();
    run(db.put_folder_redirect(None, "/a/x/", "/about", 1)).unwrap();
    run(db.put_folder_redirect(None, "/b/y/", "/a/*", 1)).unwrap();
    assert_eq!(get(&db, "/a/x/1"), (301, "/about".to_owned()));
    assert_eq!(get(&db, "/a/z"), (301, "/b/z".to_owned()));
    // These rules chain (`/b/y/*` into `/a/`), which the API and `blog restore` refuse; written
    // straight to the store, each request still takes one rule and two lookups, never more.
    let before = lookups();
    assert_eq!(get(&db, "/a/y/1"), (301, "/b/y/1".to_owned()));
    assert_eq!(
        lookups() - before,
        2,
        "the exact row, then the folders; no check of the target"
    );
}

#[test]
fn a_folder_lookup_is_one_query_and_none_for_a_root_path() {
    let db = site();
    let before = lookups();
    assert_eq!(get(&db, "/no-such-post").0, 404);
    assert_eq!(lookups() - before, 1, "the exact row only");
    let before = lookups();
    assert_eq!(get(&db, "/no/such/page").0, 404);
    assert_eq!(lookups() - before, 2, "the exact row, then the folders");
}
