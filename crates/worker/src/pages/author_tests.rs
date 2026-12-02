//! Author pages and the byline: `/author/<slug>` lists the default language, `/<lang>/author/<slug>`
//! one other site language, and each post names its author. Over the in-memory store;
//! tools/worker-test/author.test.mjs runs the same on D1.

use super::db::Db;
use super::tests_support::run;
use super::{Outcome, render, seed};
use plumblog_model::{Role, UserId};
use plumblog_store::memory::MemoryStore;
use plumblog_store::{NewUser, PostKind, PostStatus, PostStore, SavePost, UserStore};

const T0: i64 = 1_900_000_000_000;
/// Vietnamese, with stacked diacritics.
const MAI: &str = "\u{110}\u{1ED7} Th\u{1ECB} Mai";

fn get(db: &MemoryStore, path: &str) -> (u16, String) {
    match run(render(&Db(db), &Db(db), &Db(db), path, "")).unwrap() {
        Outcome::Page { status, body, .. } => (status, body),
        Outcome::Redirect(to) | Outcome::Stored(to) => (301, to),
        Outcome::TempRedirect(to) => (302, to),
    }
}

fn user(db: &MemoryStore, slug: &str, name: &str) -> UserId {
    run(db.create_user(NewUser {
        login: format!("login-{slug}"),
        slug: slug.to_owned(),
        display_name: name.to_owned(),
        bio: "a private bio".to_owned(),
        role: Role::Writer,
        password_hash: None,
        created_at: 0,
    }))
    .unwrap()
}

fn add(db: &MemoryStore, author: UserId, lang: &str, slug: &str, at: i64, status: PostStatus) {
    run(db.save_post(SavePost {
        id: None,
        expected_version: None,
        translation_group: None,
        kind: PostKind::Post,
        lang: lang.to_owned(),
        slug: slug.to_owned(),
        status,
        published_at: (status == PostStatus::Published).then_some(at),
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
        now: at,
    }))
    .unwrap();
}

fn publish(db: &MemoryStore, author: UserId, lang: &str, slug: &str, at: i64) {
    add(db, author, lang, slug, at, PostStatus::Published);
}

/// The sample site (en default, vi listed, 5 per page, origin blog.test) plus: `mai` with 2 en
/// and 7 vi posts; `bao` (a very long name) with one en post; `cuong` with a vi post only;
/// `dung` with none; `ghost` with a draft only.
fn fixture() -> MemoryStore {
    let db = MemoryStore::default();
    run(seed::sample_posts(&db)).unwrap();
    let mai = user(&db, "mai", MAI);
    publish(&db, mai, "en", "e1", T0);
    publish(&db, mai, "en", "e2", T0 + 1000);
    for i in 0..7 {
        publish(&db, mai, "vi", &format!("v{i}"), T0 + i * 1000);
    }
    let bao = user(&db, "bao", &long_name());
    publish(&db, bao, "en", "b1", T0);
    let cuong = user(&db, "cuong", "Cuong");
    publish(&db, cuong, "vi", "c1", T0);
    user(&db, "dung", "Dung");
    let ghost = user(&db, "ghost", "Ghost");
    add(&db, ghost, "en", "g1", T0, PostStatus::Draft);
    db
}

fn long_name() -> String {
    "Bartholomew-Maximilian ".repeat(8).trim().to_owned()
}

/// The post links of a listing, in order.
fn links(html: &str) -> Vec<String> {
    let Some(list) = html.split("<ol class=\"posts\">").nth(1) else {
        return Vec::new();
    };
    let list = &list[..list.find("</ol>").unwrap()];
    list.split("<a class=\"entry")
        .skip(1)
        .map(|s| {
            let h = &s[s.find("href=\"").unwrap() + 6..];
            h[..h.find('"').unwrap()].to_owned()
        })
        .collect()
}

/// Each translation group once: mai's vi posts have no en version, so they stand for their
/// groups on the en page, at their own URLs.
#[test]
fn an_author_page_lists_each_group_once_newest_first() {
    let db = fixture();
    let (status, en) = get(&db, "/author/mai");
    assert_eq!(status, 200, "{en}");
    assert_eq!(
        links(&en),
        ["/vi/v6", "/vi/v5", "/vi/v4", "/vi/v3", "/vi/v2"],
        "newest first, fallbacks at their own URL"
    );
    let (status, p2) = get(&db, "/author/mai/page/2");
    assert_eq!(status, 200);
    assert_eq!(links(&p2), ["/vi/v1", "/e2", "/vi/v0", "/e1"]);
    assert!(en.contains("<html lang=\"en\""));
    assert!(en.contains("<link rel=\"canonical\" href=\"https://blog.test/author/mai\">"));
    assert!(
        en.contains(&format!("<h1 class=\"list-title\" dir=\"auto\">{MAI}</h1>")),
        "the heading is the display name"
    );
    assert!(en.contains(&format!("<title>{MAI} - ")));
    // Language versions of the page: both languages have posts.
    assert!(en.contains("hreflang=\"vi\" href=\"https://blog.test/vi/author/mai\""));
    assert!(en.contains("hreflang=\"x-default\" href=\"https://blog.test/author/mai\""));
    // Public fields only.
    for private in ["login-mai", "a private bio", "Writer", "writer"] {
        assert!(!en.contains(private), "leaked {private:?}");
    }
}

#[test]
fn another_language_lists_each_group_once_with_paging() {
    let db = fixture();
    let (status, vi) = get(&db, "/vi/author/mai");
    assert_eq!(status, 200, "{vi}");
    assert!(vi.contains("<html lang=\"vi\""));
    assert!(vi.contains("<link rel=\"canonical\" href=\"https://blog.test/vi/author/mai\">"));
    assert_eq!(
        links(&vi),
        ["/vi/v6", "/vi/v5", "/vi/v4", "/vi/v3", "/vi/v2"],
        "newest first, one page"
    );
    assert!(vi.contains("href=\"/vi/author/mai/page/2\" rel=\"next\""));
    assert!(vi.contains("hreflang=\"en\" href=\"https://blog.test/author/mai\""));
    let (status, p2) = get(&db, "/vi/author/mai/page/2");
    assert_eq!(status, 200);
    assert_eq!(links(&p2), ["/vi/v1", "/e2", "/vi/v0", "/e1"]);
    assert!(p2.contains("href=\"/vi/author/mai\" rel=\"prev\""));
    assert!(
        !p2.contains("rel=\"alternate\" hreflang"),
        "page 2 of one language is not page 2 of another"
    );
}

#[test]
fn the_urls_have_one_form() {
    let db = fixture();
    for (from, to) in [
        ("/en/author/mai", "/author/mai"),
        ("/en/author/mai/page/2", "/author/mai/page/2"),
        ("/en/author/mai/page/1", "/author/mai"),
        ("/author/mai/page/1", "/author/mai"),
        ("/vi/author/mai/page/1", "/vi/author/mai"),
        ("/author/mai/", "/author/mai"),
        ("/vi/author/mai/", "/vi/author/mai"),
    ] {
        assert_eq!(get(&db, from), (301, to.to_owned()), "{from}");
    }
    // Unlisted language, a page past the end, and malformed paging are 404s.
    for gone in [
        "/fr/author/mai",
        "/author/mai/page/3",
        "/vi/author/mai/page/3",
        "/author/mai/page/0",
        "/author/mai/page/02",
        "/author/mai/page/x",
        "/author/mai/other",
        "/author/Mai",
        "/author/mai%2Fx",
    ] {
        assert_eq!(get(&db, gone).0, 404, "{gone}");
    }
}

#[test]
fn an_author_with_no_posts_in_the_language_is_a_404_not_an_empty_page() {
    let db = fixture();
    for path in [
        "/author/dung",
        "/vi/author/dung",
        "/author/ghost",
        "/author/nobody",
        "/vi/author/nobody",
        // Posts only in another language.
        "/author/cuong",
        "/vi/author/bao",
    ] {
        assert_eq!(get(&db, path).0, 404, "{path}");
    }
    assert_eq!(get(&db, "/vi/author/cuong").0, 200);
    assert_eq!(get(&db, "/author/bao").0, 200);
    // Only one language has the page, so there is nothing to alternate.
    assert!(
        !get(&db, "/author/bao")
            .1
            .contains("rel=\"alternate\" hreflang")
    );
}

#[test]
fn a_long_display_name_stays_whole() {
    let db = fixture();
    let name = long_name();
    let (status, page) = get(&db, "/author/bao");
    assert_eq!(status, 200);
    assert!(page.contains(&format!("dir=\"auto\">{name}</h1>")));
    let post = get(&db, "/b1").1;
    assert!(post.contains(&format!("rel=\"author\" dir=\"auto\">{name}</a>")));
}

#[test]
fn a_post_names_its_author_and_links_the_page_in_its_language() {
    let db = fixture();
    let en = get(&db, "/e1").1;
    assert!(
        en.contains(&format!(
            "<span class=\"byline\">By <a href=\"/author/mai\" rel=\"author\" dir=\"auto\">{MAI}</a></span>"
        )),
        "{en}"
    );
    let vi = get(&db, "/vi/v0").1;
    assert!(
        vi.contains(&format!(
            "<span class=\"byline\">T\u{e1}c\u{a0}gi\u{1ea3}: <a href=\"/vi/author/mai\" rel=\"author\" dir=\"auto\">{MAI}</a></span>"
        )),
        "{vi}"
    );
    // The byline never carries more than the display name and the link.
    assert!(!en.contains("login-mai") && !vi.contains("login-mai"));
}

#[test]
fn json_ld_names_the_author_with_their_page() {
    let db = fixture();
    let en = get(&db, "/e1").1;
    assert!(
        en.contains(&format!(
            "\"author\":{{\"@type\":\"Person\",\"name\":\"{MAI}\",\"url\":\"https://blog.test/author/mai\"}}"
        )),
        "{en}"
    );
    let vi = get(&db, "/vi/v0").1;
    assert!(vi.contains("\"url\":\"https://blog.test/vi/author/mai\"}"));
}

#[test]
fn a_post_in_an_unlisted_language_names_its_author_without_a_link() {
    let db = fixture();
    let mai = run(db.find_user_by_slug("mai")).unwrap().unwrap().id;
    publish(&db, mai, "fr", "f1", T0);
    let fr = get(&db, "/fr/f1").1;
    assert!(
        fr.contains(&format!("By <span dir=\"auto\">{MAI}</span>")),
        "{fr}"
    );
    assert!(!fr.contains("href=\"/fr/author") && !fr.contains("rel=\"author\""));
    assert!(fr.contains(&format!(
        "\"author\":{{\"@type\":\"Person\",\"name\":\"{MAI}\"}}"
    )));
}

#[test]
fn a_static_page_names_no_author() {
    let db = fixture();
    let mai = run(db.find_user_by_slug("mai")).unwrap().unwrap().id;
    run(db.save_post(SavePost {
        id: None,
        expected_version: None,
        translation_group: None,
        kind: PostKind::Page,
        lang: "en".to_owned(),
        slug: "about".to_owned(),
        status: PostStatus::Published,
        published_at: Some(T0),
        author_id: mai,
        title: "About".to_owned(),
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
        now: T0,
    }))
    .unwrap();
    let page = get(&db, "/about").1;
    assert!(!page.contains("class=\"byline\"") && !page.contains(MAI));
    // And it is on no author page.
    assert!(!links(&get(&db, "/author/mai").1).contains(&"/about".to_owned()));
}

#[test]
fn the_sitemap_lists_each_author_page_that_exists_per_language() {
    let db = fixture();
    let map = get(&db, "/sitemap.xml").1;
    for loc in [
        "/author/mai",
        "/vi/author/mai",
        "/author/bao",
        "/vi/author/cuong",
    ] {
        assert!(
            map.contains(&format!("<loc>https://blog.test{loc}</loc>")),
            "{loc}"
        );
    }
    for loc in [
        "/author/cuong",
        "/vi/author/bao",
        "/author/dung",
        "/vi/author/dung",
        "/author/ghost",
    ] {
        assert!(
            !map.contains(&format!("<loc>https://blog.test{loc}</loc>")),
            "{loc}"
        );
    }
    let mai = &map[map.find("<loc>https://blog.test/author/mai</loc>").unwrap()..];
    let mai = &mai[..mai.find("</url>").unwrap()];
    assert!(mai.contains("hreflang=\"vi\" href=\"https://blog.test/vi/author/mai\""));
    assert!(mai.contains("hreflang=\"x-default\" href=\"https://blog.test/author/mai\""));
    let lone = &map[map.find("<loc>https://blog.test/author/bao</loc>").unwrap()..];
    assert!(!lone[..lone.find("</url>").unwrap()].contains("hreflang"));
}

#[test]
fn a_post_stored_as_author_stays_reachable() {
    let db = fixture();
    let mai = run(db.find_user_by_slug("mai")).unwrap().unwrap().id;
    publish(&db, mai, "en", "author", T0);
    let (status, html) = get(&db, "/author");
    assert_eq!(status, 200, "{html}");
    assert!(html.contains("Title author"));
    assert_eq!(
        get(&db, "/author/mai").0,
        200,
        "and /author/<slug> is the listing"
    );
    assert!(get(&db, "/author/mai").1.contains(MAI));
    assert_eq!(get(&db, "/author/"), (301, "/author".to_owned()));
    // The same slug in another language is just a post.
    publish(&db, mai, "vi", "author", T0);
    assert!(get(&db, "/vi/author").1.contains("Title author"));
}

#[test]
fn the_name_is_reserved_for_new_posts() {
    assert!(super::routes::RESERVED.contains(&"author"));
}
