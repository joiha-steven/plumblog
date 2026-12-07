//! Stored redirects answer reader 404s (over the in-memory store, the same `Db` that reads D1).
//! The same flows run over real HTTP in tools/worker-test/redirects.test.mjs.

use super::db::Db;
use super::reader_db::REDIRECT_LOOKUPS;
use super::tests_support::run;
use super::{Outcome, render, seed};
use plumblog_store::memory::MemoryStore;
use plumblog_store::{
    PostKind, PostStatus, PostStore, RedirectStore, SavePost, SettingsStore, UserStore,
};

pub(super) fn get(db: &MemoryStore, path: &str) -> (u16, String) {
    match run(render(&Db(db), &Db(db), &Db(db), path, "")).unwrap() {
        Outcome::Page { status, body, .. } => (status, body),
        Outcome::Redirect(to) | Outcome::Stored(to) => (301, to),
        Outcome::TempRedirect(to) | Outcome::ExternalRedirect(to) => (302, to),
    }
}

fn lookups() -> usize {
    REDIRECT_LOOKUPS.with(std::cell::Cell::get)
}

pub(super) fn save(
    db: &MemoryStore,
    id: Option<plumblog_model::PostId>,
    lang: &str,
    slug: &str,
) -> plumblog_model::PostId {
    let author = run(db.list_users()).unwrap()[0].id;
    let expected_version = id.map(|id| run(db.get_post(id)).unwrap().version);
    run(db.save_post(SavePost {
        id,
        expected_version,
        translation_group: None,
        kind: PostKind::Post,
        lang: lang.to_owned(),
        slug: slug.to_owned(),
        status: PostStatus::Published,
        published_at: Some(1_000),
        author_id: author,
        title: format!("Title {slug}"),
        markdown: String::new(),
        html: "<p>x</p>".to_owned(),
        toc_json: "[]".to_owned(),
        excerpt: String::new(),
        excerpt_auto: Some(true),
        word_count: 1,
        reading_minutes: 1,
        pinned: false,
        comments_enabled: false,
        cover_media_id: None,
        series_id: None,
        series_position: None,
        word_goal: None,
        tag_ids: Vec::new(),
        media_ids: Vec::new(),
        search_text: String::new(),
        revision: None,
        client_id: None,
        now: 1_000,
    }))
    .unwrap()
}

pub(super) fn site() -> MemoryStore {
    let db = MemoryStore::default();
    run(seed::sample_posts(&db)).unwrap();
    db
}

#[test]
fn a_renamed_post_keeps_its_old_url_in_every_language() {
    let db = site();
    let en = save(&db, None, "en", "old");
    let vi = save(&db, None, "vi", "cu");
    save(&db, Some(en), "en", "new");
    save(&db, Some(vi), "vi", "moi");
    // The default language lives at the root; `/en/old` goes there first, then redirects on.
    assert_eq!(get(&db, "/old"), (301, "/new".to_owned()));
    assert_eq!(get(&db, "/vi/cu"), (301, "/vi/moi".to_owned()));
    assert_eq!(get(&db, "/new").0, 200);
    assert_eq!(get(&db, "/vi/moi").0, 200);
}

#[test]
fn an_owner_made_redirect_works_for_any_site_path() {
    let db = site();
    run(db.put_redirect("/2019/05/old-post", "/new", 1)).unwrap();
    run(db.put_redirect("/old-root", "/vi/cu", 1)).unwrap();
    assert_eq!(get(&db, "/2019/05/old-post"), (301, "/new".to_owned()));
    assert_eq!(get(&db, "/old-root"), (301, "/vi/cu".to_owned()));
}

#[test]
fn chains_are_one_hop_and_loops_never_form() {
    let db = site();
    let id = save(&db, None, "en", "a");
    save(&db, Some(id), "en", "b");
    save(&db, Some(id), "en", "c");
    assert_eq!(
        get(&db, "/a"),
        (301, "/c".to_owned()),
        "a -> b -> c is a -> c"
    );
    assert_eq!(get(&db, "/b"), (301, "/c".to_owned()));
    // Renaming back frees `/a`: it is a page again, and `/c` now redirects to it.
    save(&db, Some(id), "en", "a");
    assert_eq!(get(&db, "/a").0, 200);
    assert_eq!(get(&db, "/c"), (301, "/a".to_owned()));
    // Owner-made a -> b then b -> a: only the later row survives, so nothing cycles.
    run(db.put_redirect("/x", "/y", 2)).unwrap();
    run(db.put_redirect("/y", "/x", 3)).unwrap();
    assert_eq!(get(&db, "/x").0, 404);
    assert_eq!(get(&db, "/y"), (301, "/x".to_owned()));
}

#[test]
fn both_spellings_of_a_url_are_one_row() {
    let db = site();
    // `/z` and `/en/z` are the same URL: this row would loop on itself.
    let e = run(db.put_redirect("/en/z", "/z", 1)).unwrap_err();
    assert_eq!(e.code, plumblog_model::ErrorCode::InvalidInput);
    // Stored once, in the spelling the reader serves.
    run(db.put_redirect("/en/p", "/q/", 1)).unwrap();
    run(db.put_redirect("/p", "/r", 2)).unwrap();
    let rows = run(db.list_redirects()).unwrap();
    let rows: Vec<_> = rows
        .iter()
        .map(|r| (r.from_path.as_str(), r.to_path.as_str()))
        .collect();
    assert_eq!(rows, [("/p", "/r")]);
}

#[test]
fn an_owner_row_a_rename_and_a_trash_never_loop() {
    let db = site();
    let id = save(&db, None, "en", "b");
    run(db.put_redirect("/a", "/b", 1)).unwrap();
    assert_eq!(get(&db, "/a"), (301, "/b".to_owned()));
    // Rename b -> a: the live path /a takes over from the owner row.
    save(&db, Some(id), "en", "a");
    assert_eq!(get(&db, "/a").0, 200);
    assert_eq!(get(&db, "/b"), (301, "/a".to_owned()));
    // Trash it: the old URLs 404 or point at a live page, never at each other.
    run(db.trash_post(id, 2_000)).unwrap();
    assert_eq!(get(&db, "/a").0, 404);
    assert_eq!(get(&db, "/b"), (301, "/a".to_owned()));
}

#[test]
fn paths_are_stored_the_way_requests_arrive() {
    let db = site();
    run(db.put_redirect("/2019/05/old/", "/new", 1)).unwrap();
    run(db.put_redirect("/b\u{e0}i", "/new", 1)).unwrap();
    run(db.put_redirect("/c%c3%a0", "/new", 1)).unwrap();
    let rows = run(db.list_redirects()).unwrap();
    let from: Vec<_> = rows.iter().map(|r| r.from_path.as_str()).collect();
    assert_eq!(from, ["/2019/05/old", "/b%C3%A0i", "/c%C3%A0"]);
    assert_eq!(get(&db, "/2019/05/old"), (301, "/new".to_owned()));
    assert_eq!(get(&db, "/b%C3%A0i"), (301, "/new".to_owned()));
}

#[test]
fn unknown_paths_stay_404_with_the_theme_page() {
    let db = site();
    run(db.put_redirect("/old", "/new", 1)).unwrap();
    let (status, body) = get(&db, "/nothing-here");
    assert_eq!(status, 404);
    assert!(body.contains("<html"), "{body}");
    assert_eq!(get(&db, "/vi/nothing-here").0, 404);
}

#[test]
fn open_redirect_targets_are_refused() {
    let db = site();
    for (i, to) in [
        "//evil.test/x",
        "https://evil.test/x",
        "javascript:alert(1)",
        "\\\\evil.test",
        "/a b",
    ]
    .into_iter()
    .enumerate()
    {
        // The store (and the API) refuse these, so write the row the way an old import could.
        let from = format!("/bad{i}");
        if run(db.put_redirect(&from, to, 1)).is_ok() {
            assert_eq!(get(&db, &from).0, 404, "{to}");
        }
    }
}

#[test]
fn a_page_that_exists_costs_no_redirect_lookup() {
    let db = site();
    let before = lookups();
    assert_eq!(get(&db, "/").0, 200);
    assert_eq!(get(&db, "/first-post").0, 200);
    assert_eq!(get(&db, "/feed.xml").0, 200);
    assert_eq!(lookups(), before, "pages that exist read no redirect");
    assert_eq!(get(&db, "/nope").0, 404);
    assert_eq!(lookups(), before + 1, "a 404 reads exactly one");
}

#[test]
fn a_rename_bumps_the_content_version_so_no_cached_page_outlives_it() {
    let db = site();
    let id = save(&db, None, "en", "old");
    let v = run(plumblog_store::SiteStore::content_version(&db)).unwrap();
    save(&db, Some(id), "en", "new");
    assert!(run(plumblog_store::SiteStore::content_version(&db)).unwrap() > v);
    // Deleting a redirect bumps too, so a cached redirect-free 404 never hides a new row.
    run(db.put_redirect("/p", "/q", 1)).unwrap();
    let v = run(plumblog_store::SiteStore::content_version(&db)).unwrap();
    run(db.delete_redirect("/p")).unwrap();
    assert!(run(plumblog_store::SiteStore::content_version(&db)).unwrap() > v);
}

#[test]
fn rows_keep_their_meaning_when_the_default_language_changes() {
    let db = site();
    let id = save(&db, None, "en", "old");
    save(&db, Some(id), "en", "new");
    assert_eq!(get(&db, "/old"), (301, "/new".to_owned()));
    // The owner makes vi the default and keeps en: the en post is now under /en/.
    run(db.put_setting("site_lang", "\"vi\"", 5)).unwrap();
    run(db.put_setting("site_languages", "[\"vi\",\"en\"]", 5)).unwrap();
    run(db.put_setting("multilang", "\"by_lang\"", 1)).unwrap();
    assert_eq!(get(&db, "/en/old"), (301, "/en/new".to_owned()));
    assert_eq!(get(&db, "/en/new").0, 200);
    assert_eq!(get(&db, "/old").0, 404, "/old is no longer an en URL");
}

#[test]
fn a_language_with_digits_is_the_default_language_everywhere() {
    let db = site();
    run(db.put_setting("site_lang", "\"es-419\"", 5)).unwrap();
    run(db.put_setting("site_languages", "[\"es-419\"]", 5)).unwrap();
    let id = save(&db, None, "es-419", "viejo");
    save(&db, Some(id), "es-419", "nuevo");
    assert_eq!(get(&db, "/viejo"), (301, "/nuevo".to_owned()));
}

#[test]
fn targets_keep_their_trailing_slash_and_query() {
    let db = site();
    run(db.put_redirect("/to-vi/", "/vi/", 1)).unwrap();
    run(db.put_redirect("/to-search", "/search?q=a/", 1)).unwrap();
    assert_eq!(get(&db, "/to-vi"), (301, "/vi/".to_owned()));
    assert_eq!(get(&db, "/to-search"), (301, "/search?q=a/".to_owned()));
}

#[test]
fn old_chains_are_followed_to_five_hops_and_cycles_are_refused() {
    let db = site();
    let raw = |from: &str, to: &str| run(db.put_redirect_raw(from, to, 1)).unwrap();
    // A 2-step owner chain, and one crossing spellings (the target of /x is /en/y).
    raw("/a", "/b");
    raw("/b", "/c");
    raw("/x", "/en/y");
    raw("/y", "/z");
    assert_eq!(get(&db, "/a"), (301, "/c".to_owned()));
    assert_eq!(get(&db, "/x"), (301, "/z".to_owned()));
    for i in 1..=5 {
        raw(&format!("/h{i}"), &format!("/h{}", i + 1));
    }
    assert_eq!(get(&db, "/h1"), (301, "/h6".to_owned()), "5 hops");
    raw("/h6", "/h7");
    assert_eq!(get(&db, "/h1").0, 404, "6 hops are refused");
    assert_eq!(get(&db, "/h2"), (301, "/h7".to_owned()));
    raw("/p", "/q");
    raw("/q", "/p");
    raw("/m", "/n");
    raw("/en/n", "/en/m");
    assert_eq!(get(&db, "/p").0, 404);
    assert_eq!(get(&db, "/m").0, 404);
}

#[test]
fn stored_redirects_are_kept_for_an_hour_and_deterministic_ones_follow_the_version() {
    assert_eq!(
        super::redirect_cache_control(true),
        "public, max-age=3600",
        "a post may take the old address back, so browsers must not keep it forever"
    );
    let det = super::redirect_cache_control(false);
    assert!(
        det.contains("max-age=0") && det.contains("s-maxage="),
        "{det}"
    );
}

#[test]
fn only_stored_rows_answer_as_stored_redirects() {
    let db = site();
    let id = save(&db, None, "en", "old");
    save(&db, Some(id), "en", "new");
    let outcome = |path: &str| run(render(&Db(&db), &Db(&db), &Db(&db), path, "")).unwrap();
    assert_eq!(outcome("/old"), Outcome::Stored("/new".to_owned()));
    // The default language's prefixed URL of a live post: deterministic, edge-cacheable.
    assert_eq!(outcome("/en/new"), Outcome::Redirect("/new".to_owned()));
    // ... unless a stored row starts there: then it is the stored answer, one hop.
    assert_eq!(outcome("/en/old"), Outcome::Stored("/new".to_owned()));
}

#[test]
fn a_redirect_keeps_the_requests_query_string() {
    use super::redirect_target as t;
    assert_eq!(t("/x", Some("utm=1")), "/x?utm=1");
    assert_eq!(t("/search?q=a", Some("utm=1")), "/search?q=a&utm=1");
    assert_eq!(t("/x", None), "/x");
}

#[test]
fn the_redirects_a_query_request_can_reach_are_the_same_answers() {
    // The query is not part of routing: these are the paths of `/en/x?utm=1`, `/page/1?utm=1`
    // and `/x/?utm=1`, which `serve` answers with the query appended.
    let db = site();
    let id = save(&db, None, "en", "q-live");
    let _ = id;
    assert_eq!(get(&db, "/en/q-live"), (301, "/q-live".to_owned()));
    assert_eq!(get(&db, "/page/1"), (301, "/".to_owned()));
    assert_eq!(get(&db, "/q-live/"), (301, "/q-live".to_owned()));
}
