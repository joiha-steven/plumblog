//! The tag, series and archive index pages, the footer links to them and the related posts of a
//! post page, over the in-memory store. tools/worker-test/indexes.test.mjs runs the same on D1.

use super::seed;
use super::taxon_tests::{Add, T0, add, get, page, post};
use super::tests_support::run;
use plumblog_model::{SeriesId, TagId};
use plumblog_store::memory::MemoryStore;
use plumblog_store::{NewSeries, NewUser, PostKind, PostStatus, TaxonomyStore, UserStore};

/// 2025-06-15 in ms: another year than `T0` (2030).
const Y2025: i64 = 1_750_000_000_000;

/// The sample site's settings (en default, vi listed, origin blog.test) and an author, with no
/// posts at all.
fn empty() -> MemoryStore {
    let db = MemoryStore::default();
    run(seed::sample_settings(&db)).unwrap();
    run(db.create_user(NewUser {
        login: "author".into(),
        slug: "author".into(),
        display_name: "Author".into(),
        bio: String::new(),
        role: plumblog_model::Role::Owner,
        password_hash: None,
        created_at: 0,
    }))
    .unwrap();
    db
}

fn tag(db: &MemoryStore, slug: &str, name: &str) -> TagId {
    run(db.ensure_tag(slug, name)).unwrap()
}

fn series(db: &MemoryStore, slug: &str, title: &str, description: &str) -> SeriesId {
    run(db.create_series(NewSeries {
        slug: slug.into(),
        title: title.into(),
        description: description.into(),
    }))
    .unwrap()
}

fn tagged(lang: &str, slug: &str, at: i64, tags: &[TagId]) -> Add {
    Add {
        tags: tags.to_vec(),
        ..post(lang, slug, at)
    }
}

/// `(href, name, count text)` of each row of an index page, in page order.
fn rows(html: &str) -> Vec<(String, String, String)> {
    html.split("<li><a href=\"")
        .skip(1)
        .map(|r| {
            let (href, rest) = r.split_once('"').unwrap();
            let name = rest
                .split_once('>')
                .unwrap()
                .1
                .split_once("</a>")
                .unwrap()
                .0;
            let count = rest
                .split_once("<span class=\"count\">")
                .unwrap()
                .1
                .split_once("</span>")
                .unwrap()
                .0;
            (href.to_owned(), name.to_owned(), count.to_owned())
        })
        .collect()
}

fn row(href: &str, name: &str, count: &str) -> (String, String, String) {
    (href.to_owned(), name.to_owned(), count.to_owned())
}

/// The page's footer index links, as `(href, text)`.
fn footer(html: &str) -> Vec<(String, String)> {
    let Some(nav) = html.split("<nav class=\"foot-links\"").nth(1) else {
        return Vec::new();
    };
    nav.split("</nav>")
        .next()
        .unwrap()
        .split("<a href=\"")
        .skip(1)
        .map(|a| {
            let (href, rest) = a.split_once("\">").unwrap();
            (
                href.to_owned(),
                rest.split_once("</a>").unwrap().0.to_owned(),
            )
        })
        .filter(|(href, _)| !href.ends_with("feed.xml"))
        .collect()
}

fn link(href: &str, text: &str) -> (String, String) {
    (href.to_owned(), text.to_owned())
}

#[test]
fn the_tag_index_lists_a_languages_tags_alphabetically_with_counts() {
    let db = empty();
    let da_lat = tag(&db, "da-lat", "\u{110}\u{E0} L\u{1EA1}t");
    let an_uong = tag(&db, "an-uong", "\u{103}n u\u{1ED1}ng");
    let zebra = tag(&db, "zebra", "Zebra");
    let an = tag(&db, "an", "an");
    add(&db, tagged("en", "e1", T0, &[zebra, an]));
    add(&db, tagged("en", "e2", T0 + 1, &[zebra]));
    add(&db, tagged("vi", "v1", T0, &[da_lat, an_uong, zebra]));
    add(&db, tagged("vi", "v2", T0 + 1, &[da_lat]));

    // A count is the tag page's own total: only posts written in the page's language (zebra:
    // e1 and e2; v1 is vi).
    let (status, en) = get(&db, "/tag");
    assert_eq!(status, 200);
    assert!(en.starts_with("<!doctype html>\n<html lang=\"en\""));
    assert!(en.contains("<h1 class=\"list-title\">Tags</h1>"));
    assert_eq!(
        rows(&en),
        [
            row("/tag/an", "an", "1 post"),
            row("/tag/zebra", "Zebra", "2 posts")
        ]
    );
    assert!(
        !en.contains("\u{110}\u{E0} L\u{1EA1}t"),
        "another language's tag stays out"
    );

    // Accents fold for ordering: a-breve sorts among the a's, d-stroke among the d's.
    let (status, vi) = get(&db, "/vi/tag");
    assert_eq!(status, 200);
    assert!(vi.starts_with("<!doctype html>\n<html lang=\"vi\""));
    assert!(vi.contains("<h1 class=\"list-title\">Th\u{1EBB}</h1>"));
    assert_eq!(
        rows(&vi),
        [
            row("/vi/tag/an-uong", "\u{103}n u\u{1ED1}ng", "1 b\u{E0}i"),
            row("/vi/tag/da-lat", "\u{110}\u{E0} L\u{1EA1}t", "2 b\u{E0}i"),
            row("/vi/tag/zebra", "Zebra", "1 b\u{E0}i"),
        ]
    );
    assert!(!vi.contains(">an</a>"));
    assert!(
        page(&db, "/tag", "").2,
        "listed in the page cache like other listings"
    );
}

#[test]
fn a_very_long_tag_name_is_listed_whole() {
    let db = empty();
    let long = "M\u{1ED9}t th\u{1EBB} c\u{F3} t\u{EA}n d\u{E0}i kh\u{E1}c th\u{1B0}\u{1EDD}ng \u{111}\u{1EC3} th\u{1EED} vi\u{1EC7}c xu\u{1ED1}ng d\u{F2}ng tr\u{EA}n m\u{E0}n h\u{EC}nh h\u{1EB9}p ".repeat(3);
    let t = tag(&db, "long", long.trim());
    add(&db, tagged("vi", "v1", T0, &[t]));
    let html = get(&db, "/vi/tag").1;
    assert_eq!(rows(&html)[0].1, long.trim());
}

#[test]
fn the_series_index_has_descriptions_counts_and_one_language_each() {
    let db = empty();
    let journey = series(&db, "journey", "Rust Journey", "A long way.");
    let zeta = series(&db, "zeta", "zeta <b>", "");
    let vi_only = series(
        &db,
        "chuyen",
        "\u{110}\u{1B0}\u{1EDD}ng \u{111}i",
        "M\u{1ED9}t \u{111}o\u{1EA1}n \u{111}\u{1B0}\u{1EDD}ng d\u{E0}i",
    );
    let long = "A series name so long that it has to wrap on a phone and never push the page";
    let wide = series(&db, "wide", long, "");
    let with = |lang: &str, slug: &str, s: SeriesId, at| Add {
        series: Some((s, None)),
        ..post(lang, slug, at)
    };
    add(&db, with("en", "e1", journey, T0));
    add(&db, with("en", "e2", journey, T0 + 1));
    add(&db, with("en", "e3", zeta, T0 + 2));
    add(&db, with("en", "e4", wide, T0 + 3));
    add(&db, with("vi", "v1", vi_only, T0));
    add(&db, with("vi", "v2", journey, T0 + 1));

    let (status, en) = get(&db, "/series");
    assert_eq!(status, 200);
    assert!(en.contains("<h1 class=\"list-title\">Series</h1>"));
    assert_eq!(
        rows(&en),
        [
            row("/series/wide", long, "1 post"),
            // e1 and e2 (v2 is vi).
            row("/series/journey", "Rust Journey", "2 posts"),
            row("/series/zeta", "zeta &lt;b&gt;", "1 post"),
        ]
    );
    assert!(en.contains("<p class=\"index-desc\" dir=\"auto\">A long way.</p>"));
    assert_eq!(
        en.matches("class=\"index-desc\"").count(),
        1,
        "empty descriptions print nothing"
    );

    let (status, vi) = get(&db, "/vi/series");
    assert_eq!(status, 200);
    assert!(vi.contains("<h1 class=\"list-title\">Lo\u{1EA1}t b\u{E0}i</h1>"));
    assert_eq!(
        rows(&vi),
        [
            row(
                "/vi/series/chuyen",
                "\u{110}\u{1B0}\u{1EDD}ng \u{111}i",
                "1 b\u{E0}i"
            ),
            row("/vi/series/journey", "Rust Journey", "1 b\u{E0}i"),
        ]
    );
    assert!(vi.contains("M\u{1ED9}t \u{111}o\u{1EA1}n \u{111}\u{1B0}\u{1EDD}ng d\u{E0}i"));
}

#[test]
fn the_archive_index_lists_a_languages_years_newest_first() {
    let db = empty();
    add(&db, post("en", "e1", T0));
    add(&db, post("en", "e2", T0 + 1));
    add(&db, post("vi", "v1", T0 + 2));
    add(&db, post("en", "old", Y2025));
    add(
        &db,
        Add {
            status: PostStatus::Draft,
            ..post("en", "draft", T0 + 3_000_000_000_000)
        },
    );
    add(
        &db,
        Add {
            kind: PostKind::Page,
            ..post("en", "about", T0 + 3_000_000_000_000)
        },
    );

    let (status, html) = get(&db, "/archive");
    assert_eq!(status, 200);
    assert!(html.contains("<h1 class=\"list-title\">Archive</h1>"));
    assert_eq!(
        rows(&html),
        [
            row("/archive/2030", "2030", "2 posts"),
            row("/archive/2025", "2025", "1 post")
        ]
    );
    // By_lang: each language has its own archive of its own posts (no English archive for a
    // Vietnamese reader), with hreflang between the archives that exist.
    assert!(html.contains("hreflang=\"vi\" href=\"https://blog.test/vi/archive\""));
    assert!(html.contains("hreflang=\"x-default\" href=\"https://blog.test/archive\""));
    let (status, vi) = get(&db, "/vi/archive");
    assert_eq!(status, 200);
    assert!(vi.contains("<html lang=\"vi\""));
    assert_eq!(rows(&vi), [row("/vi/archive/2030", "2030", "1 b\u{e0}i")]);
    // A language with no post of its own has no archive: a 404, never an English one.
    run(plumblog_store::SettingsStore::put_setting(
        &db,
        "site_languages",
        "[\"en\",\"vi\",\"fr\"]",
        9,
    ))
    .unwrap();
    assert_eq!(get(&db, "/fr/archive").0, 404);
    assert_eq!(get(&db, "/en/archive"), (301, "/archive".to_owned()));
}

/// The `by_lang` archive of a language counts years as the site zone does: a post at 23:30 UTC
/// on 31 December is in the next year's archive in UTC+7, and in this year's in UTC.
#[test]
fn a_language_archive_counts_years_in_the_site_zone() {
    const NEW_YEAR_EVE_2026_UTC: i64 = 1_798_759_800_000;
    for (zone, year, other) in [
        (None, "2026", "2027"),
        (Some("Asia/Ho_Chi_Minh"), "2027", "2026"),
    ] {
        let db = empty();
        if let Some(z) = zone {
            run(plumblog_store::SettingsStore::put_setting(
                &db,
                "site_timezone",
                &format!("\"{z}\""),
                9,
            ))
            .unwrap();
        }
        add(&db, post("en", "e1", T0));
        add(&db, post("vi", "v1", NEW_YEAR_EVE_2026_UTC));
        let (status, index) = get(&db, "/vi/archive");
        assert_eq!(status, 200, "{zone:?}");
        assert!(
            index.contains(&format!("href=\"/vi/archive/{year}\"")),
            "{zone:?}: {index}"
        );
        assert!(!index.contains(&format!("/vi/archive/{other}")), "{zone:?}");
        assert!(
            get(&db, &format!("/vi/archive/{year}"))
                .1
                .contains("Title v1"),
            "{zone:?}"
        );
        assert_eq!(get(&db, &format!("/vi/archive/{other}")).0, 404, "{zone:?}");
    }
}

#[test]
fn language_prefixes_slashes_and_unlisted_languages_follow_the_other_listings() {
    let db = empty();
    let t = tag(&db, "t", "T");
    add(&db, tagged("en", "e1", T0, &[t]));
    assert_eq!(get(&db, "/en/tag"), (301, "/tag".to_owned()));
    assert_eq!(get(&db, "/en/series"), (301, "/series".to_owned()));
    assert_eq!(get(&db, "/tag/"), (301, "/tag".to_owned()));
    assert_eq!(get(&db, "/series/"), (301, "/series".to_owned()));
    assert_eq!(get(&db, "/archive/"), (301, "/archive".to_owned()));
    assert_eq!(get(&db, "/vi/tag/"), (301, "/vi/tag".to_owned()));
    assert_eq!(get(&db, "/xx/tag").0, 404, "not a site language");
    assert_eq!(get(&db, "/xx/series").0, 404);
    assert_eq!(get(&db, "/tag/page/2").0, 404, "the index is one page");
    assert_eq!(get(&db, "/Tag").0, 404);
}

#[test]
fn an_index_with_nothing_in_it_is_a_404_never_an_empty_page() {
    let db = empty();
    for path in ["/tag", "/series", "/archive", "/vi/tag", "/vi/series"] {
        assert_eq!(get(&db, path).0, 404, "{path} on an empty site");
    }
    // Drafts, pages and other languages do not fill an index.
    let t = tag(&db, "t", "T");
    let s = series(&db, "s", "S", "");
    add(
        &db,
        Add {
            status: PostStatus::Draft,
            tags: vec![t],
            series: Some((s, None)),
            ..post("en", "d", T0)
        },
    );
    add(
        &db,
        Add {
            kind: PostKind::Page,
            tags: vec![t],
            series: Some((s, None)),
            ..post("en", "p", T0)
        },
    );
    for path in ["/tag", "/series", "/archive"] {
        assert_eq!(get(&db, path).0, 404, "{path} with only a draft and a page");
    }
    add(&db, tagged("en", "e1", T0, &[t]));
    assert_eq!(get(&db, "/tag").0, 200);
    assert_eq!(get(&db, "/vi/tag").0, 404, "no vi post has a tag");
    assert_eq!(
        get(&db, "/series").0,
        404,
        "no published post is in a series"
    );
    assert_eq!(get(&db, "/archive").0, 200);
}

#[test]
fn a_post_stored_at_an_index_address_stays_reachable() {
    let db = empty();
    add(&db, post("vi", "tag", T0));
    add(&db, post("xx", "tag", T0));
    assert!(get(&db, "/vi/tag").1.contains("Title tag"));
    assert!(
        get(&db, "/xx/tag").1.contains("Title tag"),
        "even in an unlisted language"
    );
    let t = tag(&db, "t", "T");
    add(&db, tagged("vi", "v1", T0, &[t]));
    assert!(
        get(&db, "/vi/tag").1.contains("Title tag"),
        "the post wins over the index"
    );
}

#[test]
fn a_404_under_a_language_suggests_that_languages_posts() {
    let db = empty();
    add(&db, post("en", "e1", T0));
    add(&db, post("vi", "v1", T0));
    let (status, vi) = get(&db, "/vi/khong-co");
    assert_eq!(status, 404);
    assert!(vi.contains("Title v1"), "a vi reader gets vi suggestions");
    assert!(!vi.contains("Title e1"), "none from another language");
    let (status, en) = get(&db, "/khong-co");
    assert_eq!(status, 404);
    assert!(en.contains("Title e1") && !en.contains("Title v1"));
}

/// `/ja/...` on a site without Japanese (the demo, #461): `ja` is no language here, so the 404
/// is the default language's page, `<html lang="en">`, with its suggestions.
#[test]
fn a_404_under_a_prefix_that_is_no_site_language_is_in_the_default_language() {
    let db = empty();
    add(&db, post("en", "e1", T0));
    add(&db, post("vi", "v1", T0));
    for path in ["/ja/khong-co", "/ja/", "/ja/tag/x"] {
        let (status, html) = get(&db, path);
        assert_eq!(status, 404, "{path}");
        assert!(
            html.starts_with("<!doctype html>\n<html lang=\"en\""),
            "{path}:\n{html}"
        );
        assert!(
            html.contains("Title e1") && !html.contains("Title v1"),
            "{path}"
        );
    }
}

#[test]
fn an_archive_address_taken_by_a_post_is_not_listed_as_the_archive() {
    let db = empty();
    add(&db, post("en", "e1", T0));
    add(&db, post("vi", "archive", T0));
    assert!(get(&db, "/vi/archive").1.contains("Title archive"));
    let en = get(&db, "/archive").1;
    assert!(
        !en.contains("<link rel=\"alternate\" hreflang=\"vi\""),
        "no alternate at the post's address:\n{en}"
    );
    let vi_home = get(&db, "/vi/").1;
    assert_eq!(
        vi_home.matches("href=\"/vi/archive\"").count(),
        1,
        "only the post's own entry links there, not the footer:\n{vi_home}"
    );
    let sitemap = get(&db, "/sitemap.xml").1;
    assert_eq!(
        sitemap.matches("blog.test/vi/archive</loc>").count(),
        1,
        "the address is listed once, as the post"
    );
}

#[test]
fn language_versions_of_an_index_link_each_other_only_where_they_have_content() {
    let db = empty();
    let t = tag(&db, "t", "T");
    add(&db, tagged("en", "e1", T0, &[t]));
    let alone = get(&db, "/tag").1;
    assert!(
        !alone.contains("<link rel=\"alternate\" hreflang"),
        "one language has tags: no alternates"
    );
    add(&db, tagged("vi", "v1", T0, &[t]));
    for path in ["/tag", "/vi/tag"] {
        let html = get(&db, path).1;
        assert!(
            html.contains(
                "<link rel=\"alternate\" hreflang=\"en\" href=\"https://blog.test/tag\">"
            ),
            "{path}"
        );
        assert!(
            html.contains(
                "<link rel=\"alternate\" hreflang=\"vi\" href=\"https://blog.test/vi/tag\">"
            ),
            "{path}"
        );
        assert!(
            html.contains("hreflang=\"x-default\" href=\"https://blog.test/tag\""),
            "{path}"
        );
    }
    // Series exist in en only: no alternates on the series index.
    let s = series(&db, "s", "S", "");
    add(
        &db,
        Add {
            series: Some((s, None)),
            ..post("en", "e2", T0)
        },
    );
    assert!(
        !get(&db, "/series")
            .1
            .contains("<link rel=\"alternate\" hreflang")
    );
}

#[test]
fn footer_links_appear_only_for_the_indexes_the_page_language_has() {
    let db = empty();
    assert!(
        footer(&get(&db, "/").1).is_empty(),
        "a fresh site shows none"
    );
    assert!(footer(&get(&db, "/nope").1).is_empty(), "nor does its 404");

    let t = tag(&db, "t", "T");
    add(&db, post("en", "plain", T0));
    assert_eq!(
        footer(&get(&db, "/").1),
        [link("/archive", "Archive")],
        "a post without tags or series has only the archive"
    );
    add(&db, tagged("en", "e1", T0 + 1, &[t]));
    assert_eq!(
        footer(&get(&db, "/").1),
        [link("/tag", "Tags"), link("/archive", "Archive")]
    );
    assert_eq!(
        footer(&get(&db, "/e1").1),
        footer(&get(&db, "/").1),
        "on every page"
    );
    let s = series(&db, "s", "S", "");
    add(
        &db,
        Add {
            series: Some((s, None)),
            ..post("en", "e2", T0 + 2)
        },
    );
    assert_eq!(
        footer(&get(&db, "/").1),
        [
            link("/tag", "Tags"),
            link("/series", "Series"),
            link("/archive", "Archive")
        ]
    );

    // A vi post with no tag: the vi footer has no tag link (it would be a 404), and links the
    // vi archive.
    add(&db, post("vi", "v1", T0));
    assert_eq!(
        footer(&get(&db, "/vi/").1),
        [link("/vi/archive", "L\u{1B0}u tr\u{1EEF}")]
    );
    let vt = tag(&db, "vt", "VT");
    add(&db, tagged("vi", "v2", T0 + 1, &[vt]));
    assert_eq!(
        footer(&get(&db, "/vi/").1),
        [
            link("/vi/tag", "Th\u{1EBB}"),
            link("/vi/archive", "L\u{1B0}u tr\u{1EEF}")
        ]
    );
    assert_eq!(get(&db, "/vi/tag").0, 200);
}

#[test]
fn the_sitemap_lists_each_non_empty_index() {
    let db = empty();
    let map = get(&db, "/sitemap.xml").1;
    for loc in ["/tag", "/series", "/archive", "/vi/tag", "/vi/series"] {
        assert!(
            !map.contains(&format!("<loc>https://blog.test{loc}</loc>")),
            "{loc} on an empty site"
        );
    }
    let t = tag(&db, "t", "T");
    let s = series(&db, "s", "S", "");
    add(
        &db,
        Add {
            series: Some((s, None)),
            tags: vec![t],
            ..post("en", "e1", T0)
        },
    );
    add(&db, tagged("vi", "v1", T0, &[t]));
    let map = get(&db, "/sitemap.xml").1;
    for loc in ["/tag", "/series", "/archive", "/vi/tag"] {
        assert!(
            map.contains(&format!("<loc>https://blog.test{loc}</loc>")),
            "{loc}"
        );
    }
    assert!(!map.contains("<loc>https://blog.test/vi/series</loc>"));
    assert!(map.contains("<loc>https://blog.test/vi/archive</loc>"));
    assert!(map.contains("<loc>https://blog.test/vi/archive/2030</loc>"));
    let tags = &map[map.find("<loc>https://blog.test/tag</loc>").unwrap()..];
    let tags = &tags[..tags.find("</url>").unwrap()];
    assert!(tags.contains("hreflang=\"vi\" href=\"https://blog.test/vi/tag\""));
    assert!(tags.contains("hreflang=\"x-default\" href=\"https://blog.test/tag\""));
}

/// The links in the related-posts section of a post page, `None` without the section.
fn related(html: &str) -> Option<Vec<String>> {
    let section = html.split("<section class=\"related\"").nth(1)?;
    let section = section.split("</section>").next()?;
    Some(
        section
            .split("<a href=\"")
            .skip(1)
            .map(|a| a.split('"').next().unwrap().to_owned())
            .collect(),
    )
}

fn related_fixture() -> (MemoryStore, TagId, TagId, TagId) {
    let db = empty();
    let (a, b, c) = (tag(&db, "a", "A"), tag(&db, "b", "B"), tag(&db, "c", "C"));
    (db, a, b, c)
}

#[test]
fn related_posts_rank_by_shared_tags_then_newest_and_stop_at_three() {
    let (db, a, b, c) = related_fixture();
    add(&db, tagged("en", "me", T0, &[a, b]));
    add(&db, tagged("en", "a-old", T0 + 1_000, &[a]));
    add(&db, tagged("en", "both", T0 + 2_000, &[a, b]));
    add(&db, tagged("en", "b-new", T0 + 4_000, &[b]));
    add(&db, tagged("en", "a-new", T0 + 5_000, &[a, c]));
    add(&db, tagged("en", "c-only", T0 + 6_000, &[c]));
    let html = get(&db, "/me").1;
    assert!(html.contains("<h2 id=\"related_title\">Related posts</h2>"));
    assert_eq!(
        related(&html).unwrap(),
        ["/both", "/a-new", "/b-new"],
        "two shared first, then the newest of one; four candidates, three shown"
    );
    assert!(
        html.contains("<time datetime=\"2030-03-17\">"),
        "rows carry their date"
    );
    // The section sits between the article and the comments (off here) and the pager.
    assert!(html.find("</article>").unwrap() < html.find("class=\"related\"").unwrap());
}

#[test]
fn related_posts_leave_out_the_post_other_languages_drafts_and_pages() {
    let (db, a, _, _) = related_fixture();
    let en = add(&db, tagged("en", "me", T0, &[a]));
    add(
        &db,
        Add {
            group: Some(en),
            ..tagged("vi", "me-vi", T0 + 1, &[a])
        },
    );
    add(&db, tagged("vi", "vi-other", T0 + 2, &[a]));
    add(
        &db,
        Add {
            status: PostStatus::Draft,
            ..tagged("en", "draft", T0 + 3, &[a])
        },
    );
    add(
        &db,
        Add {
            kind: PostKind::Page,
            ..tagged("en", "about", T0 + 4, &[a])
        },
    );
    add(&db, tagged("en", "friend", T0 + 5, &[a]));
    assert_eq!(related(&get(&db, "/me").1).unwrap(), ["/friend"]);
    // The vi version relates vi posts only: its en translation and the en posts are out.
    assert_eq!(related(&get(&db, "/vi/me-vi").1).unwrap(), ["/vi/vi-other"]);
}

#[test]
fn a_post_with_nothing_in_common_has_no_related_section() {
    let (db, a, b, _) = related_fixture();
    add(&db, tagged("en", "lonely", T0, &[b]));
    add(&db, tagged("en", "other", T0 + 1, &[a]));
    add(&db, post("en", "untagged", T0 + 2));
    assert!(related(&get(&db, "/lonely").1).is_none());
    assert!(related(&get(&db, "/untagged").1).is_none());
    assert!(!get(&db, "/lonely").1.contains("Related posts"));
}

#[test]
fn a_static_page_has_no_related_posts() {
    let (db, a, _, _) = related_fixture();
    add(
        &db,
        Add {
            kind: PostKind::Page,
            ..tagged("en", "about", T0, &[a])
        },
    );
    add(&db, tagged("en", "friend", T0 + 1, &[a]));
    let (status, html) = get(&db, "/about");
    assert_eq!(status, 200);
    assert!(related(&html).is_none());
}

#[test]
fn long_and_vietnamese_related_titles_are_listed_escaped() {
    let (db, a, _, _) = related_fixture();
    add(&db, tagged("vi", "me", T0, &[a]));
    let long =
        "M\u{1ED9}t ti\u{EA}u \u{111}\u{1EC1} r\u{1EA5}t d\u{E0}i \u{111}\u{1EC3} th\u{1EED} xem danh s\u{E1}ch b\u{E0}i li\u{EA}n quan c\u{F3} xu\u{1ED1}ng d\u{F2}ng g\u{1ECD}n g\u{E0}ng kh\u{F4}ng <i>"
            .repeat(2);
    add(
        &db,
        Add {
            title: Some(long.clone()),
            ..tagged("vi", "dai", T0 + 1, &[a])
        },
    );
    let html = get(&db, "/vi/me").1;
    assert!(html.contains("<h2 id=\"related_title\">B\u{E0}i li\u{EA}n quan</h2>"));
    assert!(html.contains(&long.replace('<', "&lt;").replace('>', "&gt;")));
    assert_eq!(related(&html).unwrap(), ["/vi/dai"]);
}

#[test]
fn related_posts_are_cached_with_the_post_and_cost_no_extra_page() {
    let (db, a, _, _) = related_fixture();
    add(&db, tagged("en", "me", T0, &[a]));
    add(&db, tagged("en", "friend", T0 + 1, &[a]));
    let (status, _, cacheable) = page(&db, "/me", "");
    assert_eq!((status, cacheable), (200, true));
}

#[test]
fn a_post_stored_at_an_index_address_is_neither_linked_nor_in_the_sitemap() {
    let db = empty();
    let t = tag(&db, "t", "T");
    let s = series(&db, "s", "S", "");
    add(
        &db,
        Add {
            series: Some((s, None)),
            ..tagged("en", "e1", T0, &[t])
        },
    );
    add(&db, tagged("vi", "v1", T0, &[t]));
    // Legacy posts at the index addresses: the page serves them first.
    add(&db, post("vi", "tag", T0));
    add(&db, post("en", "series", T0));
    assert!(get(&db, "/vi/tag").1.contains("Title tag"));
    assert!(get(&db, "/series").1.contains("Title series"));

    // No footer link to an address that shows a post, in either language...
    assert_eq!(
        footer(&get(&db, "/").1),
        [link("/tag", "Tags"), link("/archive", "Archive")]
    );
    assert_eq!(
        footer(&get(&db, "/vi/v1").1),
        [link("/vi/archive", "L\u{1B0}u tr\u{1EEF}")]
    );
    // ...and no sitemap entry at a `<loc>` that is a post (its own entry is the post's).
    let map = get(&db, "/sitemap.xml").1;
    assert!(map.contains("<loc>https://blog.test/tag</loc>"));
    assert_eq!(
        map.matches("<loc>https://blog.test/series</loc>").count(),
        1,
        "the post only"
    );
    assert_eq!(
        map.matches("<loc>https://blog.test/vi/tag</loc>").count(),
        1,
        "the post only"
    );
    // The tag index of the default language has no alternate: the vi one is shadowed.
    assert!(
        !get(&db, "/tag")
            .1
            .contains("<link rel=\"alternate\" hreflang")
    );
}

#[test]
fn an_index_over_the_cap_drops_the_rarest_and_logs_once() {
    let db = empty();
    let ids: Vec<TagId> = (0..=super::INDEX_MAX)
        .map(|i| tag(&db, &format!("t{i}"), &format!("Tag {i:03}")))
        .collect();
    // Every tag has two posts but the first, which has one: the rarest.
    for (i, id) in ids.iter().enumerate() {
        add(&db, tagged("en", &format!("a{i}"), T0 + 1, &[*id]));
        if i > 0 {
            add(&db, tagged("en", &format!("b{i}"), T0, &[*id]));
        }
    }
    super::WARNINGS.with(|w| w.borrow_mut().clear());
    let html = get(&db, "/tag").1;
    let listed = rows(&html);
    assert_eq!(listed.len(), super::INDEX_MAX, "capped");
    assert!(
        listed.iter().all(|r| r.0 != "/tag/t0"),
        "the rarest tag is the one dropped"
    );
    assert!(listed.iter().any(|r| r.0 == "/tag/t500"));
    let cuts: Vec<String> = super::WARNINGS.with(|w| {
        w.borrow()
            .iter()
            .filter(|l| l.starts_with("index.cut"))
            .cloned()
            .collect()
    });
    assert_eq!(
        cuts,
        ["index.cut kind=tag lang=en shown=500"],
        "logged once"
    );
}
