//! A site in one language (`multilang` off), over the in-memory store: every reader page lists
//! each translation group once, by its main-language post else its original, at `/<slug>`;
//! `/<lang>/...` redirects; and the translations are invisible, byte for byte.
//! tools/worker-test/multilang-off-reader.test.mjs runs the same on D1.

use super::db::Db;
use super::tests_support::run;
use super::{Outcome, comment_target, render};
use plumblog_model::{PostId, UserId};
use plumblog_store::memory::MemoryStore;
use plumblog_store::{
    CommentStatus, CommentStore, NewComment, NewSeries, NewUser, PostKind, PostStatus, PostStore,
    RedirectStore, SavePost, SettingsStore, TaxonomyStore, UserStore,
};

type Got = (u16, String);

fn f_user(
    db: &MemoryStore,
    login: &str,
) -> impl std::future::Future<Output = plumblog_model::Result<UserId>> {
    db.create_user(NewUser {
        login: login.into(),
        slug: login.into(),
        display_name: login.to_uppercase(),
        bio: String::new(),
        role: plumblog_model::Role::Writer,
        password_hash: None,
        created_at: 0,
    })
}

/// The page without the language chips of its list rows (theme markup: a `<p>` after each row's
/// link). Panics on markup it does not know, so a theme change cannot turn this into a loop or a
/// silent no-op.
pub(super) fn unlabelled(html: &str) -> String {
    let (mut out, mut rest) = (String::new(), html);
    while let Some(at) = rest.find("<p class=\"lang-chips\">") {
        let end = rest[at..]
            .find("</p>")
            .expect("the chips group is not closed");
        out += &rest[..at];
        rest = &rest[at + end + "</p>".len()..];
    }
    out + rest
}

fn get(db: &MemoryStore, path: &str) -> Got {
    get_q(db, path, "")
}

fn get_q(db: &MemoryStore, path: &str, query: &str) -> Got {
    match run(render(&Db(db), &Db(db), &Db(db), path, query)).unwrap() {
        Outcome::Page { status, body, .. } => (status, body),
        Outcome::Redirect(to) | Outcome::Stored(to) => (301, to),
        Outcome::TempRedirect(to) | Outcome::ExternalRedirect(to) => (302, to),
    }
}

struct Fixture {
    db: MemoryStore,
    author: UserId,
    tag: plumblog_model::TagId,
    series: plumblog_model::SeriesId,
    /// A tag, a series and an author used by `ban-goc` alone (written in another language).
    solo: (plumblog_model::TagId, plumblog_model::SeriesId, UserId),
    /// Only `ban-goc` has a tag and a series; the main language's posts have none.
    bare: bool,
}

impl Fixture {
    fn post(
        &self,
        lang: &str,
        slug: &str,
        at: i64,
        group: Option<PostId>,
        kind: PostKind,
    ) -> PostId {
        self.save(lang, slug, at, group, kind, None)
    }

    /// Saves a post; `again` is the id of the post to rewrite (a rename).
    fn save(
        &self,
        lang: &str,
        slug: &str,
        at: i64,
        group: Option<PostId>,
        kind: PostKind,
        again: Option<PostId>,
    ) -> PostId {
        let alone = slug.starts_with("ban-goc") && !slug.ends_with("-fr");
        let tagged = kind == PostKind::Post && (alone || !self.bare);
        let (tag, series, author) = if alone {
            self.solo
        } else {
            (self.tag, self.series, self.author)
        };
        run(self.db.save_post(SavePost {
            id: again,
            expected_version: again.map(|id| run(self.db.get_post(id)).unwrap().version),
            translation_group: group,
            kind,
            lang: lang.to_owned(),
            slug: slug.to_owned(),
            status: PostStatus::Published,
            published_at: Some(at * 1000),
            author_id: author,
            title: format!("Title {slug}"),
            markdown: String::new(),
            html: format!("<p>Body of {slug} with plum</p>"),
            toc_json: "[]".to_owned(),
            excerpt: format!("Excerpt of {slug}"),
            excerpt_auto: Some(false),
            word_count: 5,
            reading_minutes: 1,
            pinned: slug == "m3",
            comments_enabled: matches!(slug, "m4" | "ban-goc" | "ban-goc-fr"),
            cover_media_id: None,
            series_id: tagged.then_some(series),
            series_position: tagged.then_some(at),
            word_goal: None,
            tag_ids: match (tagged, alone) {
                (false, _) => Vec::new(),
                (true, false) => vec![tag],
                (true, true) => vec![self.tag, tag],
            },
            media_ids: Vec::new(),
            search_text: format!("plum {slug}"),
            revision: None,
            client_id: None,
            now: at * 1000,
        }))
        .unwrap()
    }
}

/// Main language `en`, `multilang` off, 2 per page, `site_languages` kept (vi, fr). Main posts
/// `m1`..`m5` (`m3` pinned), a page `about`, and a Vietnamese post `ban-goc` with no English
/// version. With `translations`: `m1-vi`, `m2-fr`, `about-vi` and a French translation of
/// `ban-goc`, all saved after the rest so the others keep their ids.
fn site(translations: bool) -> Fixture {
    build(translations, false)
}

fn build(translations: bool, bare: bool) -> Fixture {
    let db = MemoryStore::default();
    for (k, v) in [
        ("site_title", "\"Plum\""),
        ("site_lang", "\"en\""),
        ("site_languages", "[\"vi\",\"fr\"]"),
        ("multilang", "\"off\""),
        ("site_per_page", "2"),
        ("origin", "\"https://blog.test\""),
        // With the origin, a comment form on every post that takes comments.
        ("turnstile_site_key", "\"key\""),
    ] {
        run(db.put_setting(k, v, 1)).unwrap();
    }
    let author = run(db.create_user(NewUser {
        login: "alice".into(),
        slug: "alice".into(),
        display_name: "Alice".into(),
        bio: String::new(),
        role: plumblog_model::Role::Owner,
        password_hash: None,
        created_at: 0,
    }))
    .unwrap();
    let tag = run(db.ensure_tag("t", "T")).unwrap();
    let series = run(db.create_series(NewSeries {
        slug: "s".into(),
        title: "S".into(),
        description: String::new(),
    }))
    .unwrap();
    let bob = run(f_user(&db, "bob")).unwrap();
    let solo_tag = run(db.ensure_tag("solo-tag", "Solo tag")).unwrap();
    let solo_series = run(db.create_series(NewSeries {
        slug: "solo-series".into(),
        title: "Solo series".into(),
        description: String::new(),
    }))
    .unwrap();
    let f = Fixture {
        db,
        author,
        tag,
        series,
        solo: (solo_tag, solo_series, bob),
        bare,
    };
    let post = PostKind::Post;
    let ids: Vec<PostId> = (1..=5)
        .map(|i| f.post("en", &format!("m{i}"), 1000 + i * 100, None, post))
        .collect();
    let about = f.post("en", "about", 1050, None, PostKind::Page);
    let origin = f.post("vi", "ban-goc", 1250, None, post);
    for on in [ids[3], origin] {
        run(f.db.add_comment(NewComment {
            post_id: on,
            parent_id: None,
            author_name: "Reader".into(),
            body: "Nice".into(),
            body_html: Some("<p>Nice</p>\n".into()),
            status: CommentStatus::Approved,
            created_at: 1_500_000,
        }))
        .unwrap();
    }
    if translations {
        f.post("vi", "m1-vi", 1110, Some(ids[0]), post);
        f.post("fr", "m2-fr", 1210, Some(ids[1]), post);
        f.post("vi", "about-vi", 1060, Some(about), PostKind::Page);
        let fr = f.post("fr", "ban-goc-fr", 1260, Some(origin), post);
        // A comment on a translation (as the API or an import can leave): never shown.
        run(f.db.add_comment(NewComment {
            post_id: fr,
            parent_id: None,
            author_name: "Reader".into(),
            body: "Hidden".into(),
            body_html: Some("<p>Hidden</p>\n".into()),
            status: CommentStatus::Approved,
            created_at: 1_500_000,
        }))
        .unwrap();
    }
    f
}

#[test]
fn the_representative_is_served_at_the_plain_url() {
    let db = site(true).db;
    // An original with no main-language version: the chrome is the site's, the text keeps its
    // own `lang`, and nothing says it is another language's.
    let (status, html) = get(&db, "/ban-goc");
    assert_eq!(status, 200);
    assert!(html.contains("<html lang=\"en\""), "{html}");
    assert!(html.contains("<article lang=\"vi\">"));
    assert!(html.contains("<link rel=\"canonical\" href=\"https://blog.test/ban-goc\">"));
    for gone in ["noindex", "class=\"untranslated\"", "class=\"langs\""] {
        assert!(!html.contains(gone), "{gone} on an original");
    }
    // Its fr translation is linked as hreflang, with the original as x-default.
    assert!(
        html.contains("hreflang=\"fr\" href=\"https://blog.test/fr/ban-goc-fr\""),
        "{html}"
    );
    assert!(
        !html.contains("x-default"),
        "no version in the main language"
    );
    // A main-language post with translations: the same, its vi version at `/vi/<slug>`.
    let (status, html) = get(&db, "/m1");
    assert_eq!(status, 200);
    assert!(
        html.contains("hreflang=\"vi\" href=\"https://blog.test/vi/m1-vi\""),
        "{html}"
    );
    assert!(html.contains("hreflang=\"x-default\" href=\"https://blog.test/m1\""));
    // A translation has no root URL of its own: it is at `/<lang>/<slug>` (see
    // `a_translation_is_read_at_its_prefixed_url`).
    assert_eq!(get(&db, "/m1-vi").0, 404);
    assert_eq!(get(&db, "/ban-goc-fr").0, 404);
    assert_eq!(get(&db, "/about-vi").0, 404);
    assert_eq!(get(&db, "/about").0, 200);
}

/// A translation is read at `/<lang>/<slug>` while off: its own canonical, hreflang among the
/// group (the group's own post at the root), the article in its own language inside the site's
/// chrome, indexable, no switcher, and no comment form (comments live on the group's own page).
/// The audit's S1: a translation's page keeps the site's header menu and footer links (the one
/// set of index pages a site in one language has), not just the feed.
#[test]
fn a_translation_keeps_the_sites_menu_and_footer_links() {
    let foot = |h: &str| {
        h.split("<nav class=\"foot-links\"")
            .nth(1)
            .map(|n| n.split("</nav>").next().unwrap().to_owned())
    };
    // Off: the translation wears the site's chrome (`<html lang="en">`), so its menus are the
    // site's, labelled in the site language and linking the site's only index pages.
    let db = site(true).db;
    let (_, original) = get(&db, "/m1");
    let (status, html) = get(&db, "/vi/m1-vi");
    assert_eq!(status, 200);
    assert!(html.contains("<html lang=\"en\""));
    let want = foot(&original).expect("the original lists the footer links");
    assert!(want.contains("<a href=\"/tag\">Tags</a>"), "{want}");
    assert!(want.contains("<a href=\"/archive\">Archive</a>"), "{want}");
    assert_eq!(foot(&html).as_deref(), Some(want.as_str()));
    assert!(html.contains("<details class=\"menu\">"), "the header menu");
    // By language: the vi page is vi throughout, its footer labelled in vi and linking vi's own lists.
    run(db.put_setting("multilang", "\"by_lang\"", 2)).unwrap();
    let (status, html) = get(&db, "/vi/m1-vi");
    assert_eq!(status, 200);
    assert!(html.contains("<html lang=\"vi\""));
    let vi = foot(&html).expect("the vi page lists the footer links");
    for item in [
        "<a href=\"/vi/tag\">Th\u{1ebb}</a>",
        "<a href=\"/vi/archive\">L\u{1b0}u tr\u{1eef}</a>",
        "<a href=\"/vi/feed.xml\">",
    ] {
        assert!(vi.contains(item), "{item} in {vi}");
    }
    assert!(!vi.contains(">Tags<") && !vi.contains(">Archive<"), "{vi}");
}

#[test]
fn a_translation_is_read_at_its_prefixed_url() {
    let db = site(true).db;
    let (status, html) = get(&db, "/vi/m1-vi");
    assert_eq!(status, 200, "{html}");
    assert!(html.contains("<html lang=\"en\""), "the site's chrome");
    assert!(
        html.contains("<article lang=\"vi\">"),
        "the text's own language"
    );
    assert!(html.contains("<link rel=\"canonical\" href=\"https://blog.test/vi/m1-vi\">"));
    assert!(
        html.contains("hreflang=\"vi\" href=\"https://blog.test/vi/m1-vi\""),
        "{html}"
    );
    assert!(html.contains("hreflang=\"en\" href=\"https://blog.test/m1\""));
    assert!(html.contains("hreflang=\"x-default\" href=\"https://blog.test/m1\""));
    for gone in [
        "noindex",
        "class=\"untranslated\"",
        "class=\"langs\"",
        "<form class=\"comment",
    ] {
        assert!(!html.contains(gone), "{gone}");
    }
    // The post head links the group's other languages as chips (the group's own page among
    // them), never its own.
    assert!(
        html.contains(
            "<a href=\"/m1\" hreflang=\"en\"><span aria-hidden=\"true\" lang=\"en\">EN</span><span class=\"vh\">Also in: <span lang=\"en\">English</span></span></a>"
        ) && !html.contains("hreflang=\"vi\"><span aria-hidden"),
        "{html}"
    );
    // Where the group's own post is another language's original, it is linked at the root.
    let (status, html) = get(&db, "/fr/ban-goc-fr");
    assert_eq!(status, 200, "{html}");
    assert!(
        html.contains("hreflang=\"vi\" href=\"https://blog.test/ban-goc\""),
        "{html}"
    );
    assert!(html.contains("<link rel=\"canonical\" href=\"https://blog.test/fr/ban-goc-fr\">"));
    // Comments live on the group's own page: the translation shows neither the form nor the
    // thread, though it takes comments and has an approved one.
    assert!(
        !html.contains("Hidden") && !html.contains("class=\"comments"),
        "{html}"
    );
    let own = get(&db, "/ban-goc").1;
    assert!(own.contains("<p>Nice</p>") && !own.contains("Hidden"));
    // Neighbours and related posts link the URLs the site serves: the plain URL of each group's
    // own post, never a translation's.
    // `ban-goc-fr` (1260) sits after its group's own post `ban-goc` (1250), before `m3`.
    assert!(html.contains("class=\"prev\" href=\"/ban-goc\""), "{html}");
    assert!(html.contains("class=\"next\" href=\"/m3\""), "{html}");
    let (_, rep) = get(&db, "/m1");
    // The language labels (in the post's header) link the versions on purpose: only what
    // follows the header is checked.
    for page in [&html, &rep] {
        let page = page
            .split_once("class=\"post-head\"")
            .and_then(|(_, rest)| rest.split_once("</header>"))
            .map_or("", |(_, rest)| rest);
        assert!(
            page.contains("class=\"pager\""),
            "the part after the header: {page}"
        );
        for href in [
            "href=\"/vi/",
            "href=\"/fr/",
            "href=\"/m1-vi\"",
            "href=\"/m2-fr\"",
            "href=\"/ban-goc-fr\"",
        ] {
            assert!(!page.contains(href), "{href}: {page}");
        }
    }
}

/// A translation whose slug is router-owned (saved before the rule existed) has no page at
/// `/<lang>/<slug>`: the sitemap and the group's hreflang leave it out.
#[test]
fn a_legacy_translation_with_a_router_owned_slug_is_not_advertised() {
    let f = site(true);
    let m5 = run(f.db.find_post("en", "m5")).unwrap().unwrap().id;
    let labels = |db: &MemoryStore| {
        let all = get(db, "/").1 + &get(db, "/page/2").1 + &get(db, "/page/3").1;
        all.matches("class=\"lang-chips\"").count()
    };
    let before = labels(&f.db);
    f.post("vi", "archive", 1520, Some(m5), PostKind::Post);
    let db = f.db;
    // The row of `m5` gets no label for it either: the post page does not link it.
    assert_eq!(labels(&db), before, "a label for a version nobody can read");
    let map = get(&db, "/sitemap.xml").1;
    assert!(map.contains("https://blog.test/m1"), "{map}");
    assert!(!map.contains("/vi/archive"), "{map}");
    let page = get(&db, "/m5").1;
    assert!(!page.contains("/vi/archive"), "{page}");
}

/// `/<lang>/<word>` is a post unless the router answers it: `is_lang_owned` says which, for
/// every reserved word, from the router itself.
#[test]
fn the_language_owned_words_are_the_ones_the_router_answers_under_a_prefix() {
    use super::routes::{RESERVED, Route, is_lang_owned, parse};
    for word in RESERVED {
        let post = matches!(parse(&format!("/vi/{word}")), Route::Post { .. });
        assert_eq!(post, !is_lang_owned(word), "/vi/{word}");
    }
}

/// A translation whose slug is a reserved word the router does not take under a prefix
/// (`media`) is read at `/vi/media`, so it is advertised: in the sitemap and the hreflang.
#[test]
fn a_translation_at_a_reserved_word_the_router_leaves_alone_is_advertised() {
    let f = site(true);
    let m5 = run(f.db.find_post("en", "m5")).unwrap().unwrap().id;
    f.post("vi", "media", 1520, Some(m5), PostKind::Post);
    let db = f.db;
    assert_eq!(get(&db, "/vi/media").0, 200);
    assert!(
        get(&db, "/sitemap.xml")
            .1
            .contains("https://blog.test/vi/media")
    );
    assert!(
        get(&db, "/m5")
            .1
            .contains("hreflang=\"vi\" href=\"https://blog.test/vi/media\"")
    );
}

/// The group's versions are read whatever `site_languages` lists: with none, or only the main
/// language, a translation is still linked both ways.
#[test]
fn translations_are_linked_whatever_site_languages_lists() {
    for languages in ["[]", "[\"en\"]"] {
        let db = site(true).db;
        run(db.put_setting("site_languages", languages, 2)).unwrap();
        let rep = get(&db, "/m1").1;
        assert!(
            rep.contains("hreflang=\"vi\" href=\"https://blog.test/vi/m1-vi\""),
            "{languages}: {rep}"
        );
        let tr = get(&db, "/vi/m1-vi");
        assert_eq!(tr.0, 200, "{languages}");
        assert!(
            tr.1.contains("hreflang=\"en\" href=\"https://blog.test/m1\""),
            "{languages}: {}",
            tr.1
        );
    }
}

#[test]
fn lists_link_the_plain_url_and_label_the_translations() {
    let db = site(true).db;
    for path in ["/", "/page/2", "/tag/t", "/series/s", "/author/alice"] {
        let (status, html) = get(&db, path);
        assert_eq!(status, 200, "{path}");
        // No row is a translation's, no language switcher, no by_lang badge: only the chips
        // after a row link a translation.
        let html = unlabelled(&html);
        for gone in [
            "/vi/",
            "/fr/",
            "class=\"lang-badge\"",
            "hreflang",
            "class=\"langs\"",
        ] {
            assert!(!html.contains(gone), "{path}: {gone}");
        }
        assert!(!html.contains("m1-vi") && !html.contains("m2-fr"), "{path}");
    }
    // A row with a translation links its other languages as chips after the row (the row is
    // one link), never the shown one; screen readers get each language's name.
    let all = get(&db, "/").1 + &get(&db, "/page/2").1 + &get(&db, "/page/3").1;
    assert!(
        all.contains(
            "<a href=\"/vi/m1-vi\" hreflang=\"vi\"><span aria-hidden=\"true\" lang=\"vi\">VI</span><span class=\"vh\">Also in: <span lang=\"vi\">Ti\u{1ebf}ng Vi\u{1ec7}t</span></span></a>"
        ),
        "{all}"
    );
    // m2's row and the original's (in vi, with its fr translation) each link fr; a post with
    // none has no chips, and no row offers the language it shows.
    assert_eq!(all.matches("lang=\"fr\">FR</span>").count(), 2);
    assert_eq!(all.matches("lang=\"vi\">VI</span>").count(), 1);
    assert!(!all.contains("lang=\"en\">EN</span>"));
    assert_eq!(all.matches("class=\"lang-chips\"").count(), 3);
    // The original is listed once, at its plain URL, and is its own text's language.
    let home = get(&db, "/").1 + &get(&db, "/page/2").1 + &get(&db, "/page/3").1;
    assert_eq!(home.matches("href=\"/ban-goc\"").count(), 1);
    assert!(home.contains("<h3 class=\"entry-title\" lang=\"vi\">Title ban-goc</h3>"));
    // An original written elsewhere links plain URLs only: no `/vi/` anywhere on its page.
    let original = get(&db, "/ban-goc").1;
    assert!(!original.contains("href=\"/vi/"), "{original}");
    assert!(
        original.contains("<a href=\"/fr/ban-goc-fr\" hreflang=\"fr\""),
        "{original}"
    );
    // The post page: related posts, series and neighbours link plain URLs too.
    let page = get(&db, "/m4").1;
    assert!(!page.contains("/vi/") && !page.contains("/fr/"));
    assert!(page.contains("href=\"/m3\"") && page.contains("href=\"/m5\""));
}

#[test]
fn language_prefixed_urls_redirect_without_the_prefix() {
    let db = site(true).db;
    let moved = |path: &str| get(&db, path);
    for (from, to) in [
        // A post goes to its group's representative, whatever slug it was asked by.
        ("/vi/ban-goc", "/ban-goc"),
        ("/en/m1", "/m1"),
        // Everything else is the same path without the prefix.
        ("/vi/", "/"),
        ("/vi/page/1", "/"),
        ("/vi/page/2", "/page/2"),
        ("/vi/tag/t", "/tag/t"),
        ("/vi/tag/t/page/2", "/tag/t/page/2"),
        ("/vi/tag/t/page/1", "/tag/t"),
        ("/fr/series/s", "/series/s"),
        ("/vi/author/alice", "/author/alice"),
        ("/vi/tag", "/tag"),
        ("/vi/series", "/series"),
        ("/vi/feed.xml", "/feed.xml"),
        ("/vi/rss.xml", "/rss.xml"),
        ("/vi/feed.json", "/feed.json"),
        ("/vi/search", "/search"),
    ] {
        assert_eq!(moved(from), (301, to.to_owned()), "{from}");
    }
    assert_eq!(
        get_q(&db, "/vi/search", "plum pie"),
        (301, "/search?q=plum+pie".to_owned())
    );
    // No such post, in any language: a 404, not a guess. A translation is read where it is.
    assert_eq!(get(&db, "/vi/nope").0, 404);
    assert_eq!(get(&db, "/xx/m1-vi").0, 404);
    for translation in ["/vi/m1-vi", "/fr/m2-fr", "/fr/ban-goc-fr", "/vi/about-vi"] {
        assert_eq!(get(&db, translation).0, 200, "{translation}");
    }
    // `/abc/` stays a trailing-slash form of the post `abc`.
    assert_eq!(get(&db, "/m1/"), (301, "/m1".to_owned()));
}

#[test]
fn feeds_sitemap_and_llms_list_the_representatives() {
    let db = site(true).db;
    for path in ["/feed.xml", "/rss.xml", "/feed.json", "/llms.txt"] {
        let (status, body) = get(&db, path);
        assert_eq!(status, 200, "{path}");
        assert!(body.contains("https://blog.test/ban-goc"), "{path}");
        assert!(body.contains("https://blog.test/m5"), "{path}");
        for gone in ["m1-vi", "m2-fr", "ban-goc-fr", "/vi/", "/fr/"] {
            assert!(!body.contains(gone), "{path}: {gone}");
        }
    }
    let (_, map) = get(&db, "/sitemap.xml");
    assert!(map.contains("https://blog.test/ban-goc") && map.contains("https://blog.test/about"));
    // Feeds and llms.txt list each group once; the sitemap also lists every translation at its
    // own URL, the group linked as hreflang.
    for url in [
        "https://blog.test/vi/m1-vi",
        "https://blog.test/fr/m2-fr",
        "https://blog.test/fr/ban-goc-fr",
        "https://blog.test/vi/about-vi",
    ] {
        assert!(map.contains(&format!("<loc>{url}</loc>")), "sitemap: {url}");
    }
    assert!(
        map.contains("hreflang=\"vi\" href=\"https://blog.test/vi/m1-vi\""),
        "{map}"
    );
}

#[test]
fn search_lists_the_representatives_at_plain_urls() {
    let db = site(true).db;
    let (status, html) = get_q(&db, "/search", "plum");
    assert_eq!(status, 200);
    assert!(html.contains("href=\"/ban-goc\"") && html.contains("href=\"/m1\""));
    assert!(
        !html.contains("m1-vi") && !html.contains("/vi/") && !html.contains("class=\"lang-badge\"")
    );
}

/// Translations stay out of every listing: a site whose other-language posts are all
/// translations of main posts lists, on every page but a post's own and the sitemap, as the
/// site that never had them.
#[test]
fn translations_leave_no_trace_on_any_listing() {
    let with = site(true).db;
    let without = site(false).db;
    let pages = [
        ("/", ""),
        ("/page/2", ""),
        ("/page/3", ""),
        ("/tag/t", ""),
        ("/tag/t/page/2", ""),
        ("/series/s", ""),
        ("/author/alice", ""),
        ("/tag", ""),
        ("/series", ""),
        ("/tag/solo-tag", ""),
        ("/series/solo-series", ""),
        ("/author/bob", ""),
        ("/m4", ""),
        ("/archive", ""),
        ("/archive/1970", ""),
        ("/archive/1970/page/2", ""),
        ("/archive/1970/page/3", ""),
        ("/search", "plum"),
        ("/feed.xml", ""),
        ("/rss.xml", ""),
        ("/feed.json", ""),
        ("/llms.txt", ""),
        ("/robots.txt", ""),
        ("/nope", ""),
        ("/vi/nope", ""),
        ("/page/9", ""),
    ];
    // Translations add only the language labels beside their group's row: cut them out.
    for (path, q) in pages {
        let (a, b) = (get_q(&with, path, q), get_q(&without, path, q));
        let a = (a.0, unlabelled(&a.1));
        // Both sides answer what the page is meant to: a page that 404s on both would pass.
        let want = if ["/nope", "/vi/nope", "/page/9"].contains(&path) {
            404
        } else {
            200
        };
        assert_eq!((a.0, b.0), (want, want), "{path}: status");
        assert!(
            a.1 == b.1,
            "{path}: body differs\n--- with\n{}\n--- without\n{}",
            a.1,
            b.1
        );
    }
}

/// While `by_lang`, the same site keeps its prefixed URLs and language marks, and lists strictly:
/// the en home has no vi post standing in for a missing translation (decision
/// 2026-12-05-by-lang-strict); the vi home has it.
#[test]
fn by_lang_keeps_prefixed_urls_and_marks() {
    let f = site(true);
    run(f.db.put_setting("multilang", "\"by_lang\"", 2)).unwrap();
    let db = f.db;
    assert_eq!(get(&db, "/ban-goc").0, 404);
    let (status, html) = get(&db, "/vi/ban-goc");
    assert_eq!(status, 200);
    assert!(html.contains("<html lang=\"vi\""));
    assert_eq!(get(&db, "/vi/m1-vi").0, 200);
    let home = get(&db, "/").1 + &get(&db, "/page/2").1 + &get(&db, "/page/3").1;
    assert!(
        !home.contains("href=\"/vi/ban-goc\""),
        "no fallback row on the en home"
    );
    assert!(!home.contains("class=\"lang-badge\""));
    assert!(home.contains("hreflang=\"vi\""));
    // Chips in by_lang too: the en row of m1 links its vi version, the vi home the same
    // group the other way round; the post page links the other version at its prefixed URL.
    assert!(home.contains(
        "<a href=\"/vi/m1-vi\" hreflang=\"vi\"><span aria-hidden=\"true\" lang=\"vi\">VI</span>"
    ));
    assert!(
        get(&db, "/m1")
            .1
            .contains("<a href=\"/vi/m1-vi\" hreflang=\"vi\"")
    );
    let vi_home = get(&db, "/vi/").1 + &get(&db, "/vi/page/2").1 + &get(&db, "/vi/page/3").1;
    assert!(vi_home.contains("href=\"/vi/ban-goc\""));
    assert!(
        vi_home.contains(
            "<a href=\"/m1\" hreflang=\"en\"><span aria-hidden=\"true\" lang=\"en\">EN</span>"
        ),
        "{vi_home}"
    );
    // A one-language site shows no label.
    let one = build(true, false);
    run(one.db.put_setting("site_languages", "[]", 3)).unwrap();
    assert!(!get(&one.db, "/").1.contains("class=\"lang-chips"));
}

/// The labels' read (the versions of a page's posts, one statement) happens only on a site that
/// stores more than one language: with one, a page costs what it cost before the labels.
#[test]
fn the_labels_read_only_on_a_multi_language_site() {
    use super::tests::Fixture;
    let reads = |stored: &[&str], translated: bool| {
        let f = Fixture::new(|posts, settings| {
            settings.stored_languages = stored.iter().map(|l| (*l).to_owned()).collect();
            for p in posts.iter_mut() {
                if translated {
                    p.translations = vec![("vi".to_owned(), "ban-dich".to_owned())];
                }
            }
        });
        let db = MemoryStore::default();
        let page = run(render(&f, &Db(&db), &Db(&db), "/", "")).unwrap();
        assert!(matches!(page, Outcome::Page { .. }));
        f.reads.get()
    };
    let plain = reads(&["en"], false);
    assert_eq!(
        reads(&["en"], true),
        plain,
        "one stored language: no extra read"
    );
    assert_eq!(
        reads(&["en", "vi"], true),
        plain + 1,
        "two: one statement for the page"
    );
}

/// Same slug in different groups (the settings clash check refuses turning off then, so only a
/// later write reaches it): the reader keeps the clash check's rule. The main language's row
/// wins, whatever its kind; between originals in other languages the smaller id does.
#[test]
fn a_shared_slug_resolves_by_the_clash_rule() {
    let f = site(false);
    let page = |lang: &str, at: i64| f.post(lang, "dup", at, None, PostKind::Page);
    let fr_page = page("fr", 1300);
    let vi_page = page("vi", 1310);
    let html = get(&f.db, "/dup").1;
    assert!(html.contains("Title dup"));
    let body = |id| run(f.db.get_post(id)).unwrap().lang;
    // Two originals: the first written (the fr page) stands at `/dup`.
    assert!(html.contains("<article lang=\"fr\">"), "{html}");
    assert_eq!((body(fr_page), body(vi_page)), ("fr".into(), "vi".into()));
    // A main-language post with the slug takes it over, as the clash check's listing does.
    f.post("en", "dup", 1320, None, PostKind::Post);
    assert!(!get(&f.db, "/dup").1.contains("<article lang=\"fr\">"));
}

/// The archive lists each group once, by its representative, at its plain URL, and counts and
/// years follow: a year holding only translations is not one.
#[test]
fn the_archive_lists_the_representatives() {
    let f = site(true);
    // A translation published in 2005 (ms), the only post of that year.
    let en = run(f.db.find_post("en", "m5")).unwrap().unwrap();
    f.post(
        "vi",
        "m5-vi",
        1_104_537_600 + 5,
        Some(en.translation_group),
        PostKind::Post,
    );
    let db = f.db;
    let index = get(&db, "/archive").1;
    assert!(index.contains("href=\"/archive/1970\""), "{index}");
    assert!(!index.contains("/archive/2005"), "{index}");
    // 5 main posts and the original: the translations are not counted.
    assert!(index.contains('6'), "{index}");
    let mut seen = String::new();
    for path in [
        "/archive/1970",
        "/archive/1970/page/2",
        "/archive/1970/page/3",
    ] {
        let (status, html) = get(&db, path);
        assert_eq!(status, 200, "{path}");
        // No row is a translation's (the chips after a row link them).
        let html = unlabelled(&html);
        assert!(!html.contains("/vi/") && !html.contains("/fr/"), "{path}");
        for gone in ["m1-vi", "m5-vi", "m2-fr", "ban-goc-fr"] {
            assert!(!html.contains(gone), "{path}: {gone}");
        }
        seen += &html;
    }
    assert_eq!(seen.matches("href=\"/ban-goc\"").count(), 1);
    assert_eq!(get(&db, "/archive/1970/page/4").0, 404);
    assert_eq!(get(&db, "/archive/2005").0, 404);
}

/// Neighbours and related posts are the representatives, whatever their language: an original
/// in another language has them, and sits between main posts in theirs.
#[test]
fn neighbours_and_related_follow_the_representatives() {
    let db = site(true).db;
    // `ban-goc` (1250) lies between m2 (1200) and m3 (1300).
    let page = get(&db, "/ban-goc").1;
    assert!(page.contains("class=\"prev\" href=\"/m2\""), "{page}");
    assert!(page.contains("class=\"next\" href=\"/m3\""), "{page}");
    let related = page.split("class=\"related\"").nth(1).unwrap_or_default();
    assert!(
        related.contains("href=\"/m"),
        "related of an original: {page}"
    );
    // The translations between them are not neighbours.
    assert!(!page.contains("m1-vi") && !page.contains("m2-fr"));
    // And the original is the older neighbour of the next main post.
    let m3 = get(&db, "/m3").1;
    assert!(m3.contains("class=\"prev\" href=\"/ban-goc\""), "{m3}");
    let m2 = get(&db, "/m2").1;
    assert!(m2.contains("class=\"next\" href=\"/ban-goc\""), "{m2}");
}

/// Comments go through `/<slug>/comments`, for any representative: the form posts there, and
/// the comment route finds the post the page shows. Nothing else takes one.
#[test]
fn comments_resolve_through_the_representative() {
    let db = site(true).db;
    for (slug, lang) in [("ban-goc", "vi"), ("m4", "en")] {
        let html = get(&db, &format!("/{slug}")).1;
        assert!(
            html.contains(&format!("action=\"/{slug}/comments\"")),
            "{slug}: {html}"
        );
        assert!(html.contains("<p>Nice</p>"), "{slug}");
        let target = run(comment_target(&db, None, slug)).unwrap();
        let id = run(db.find_post(lang, slug)).unwrap().unwrap().id;
        assert_eq!(target, Some((id, true)), "{slug}");
    }
    // A translation is no page of its own, so it takes no comment; neither does a prefixed form.
    for (lang, slug) in [
        (None, "m1-vi"),
        (None, "ban-goc-fr"),
        (Some("vi"), "ban-goc"),
    ] {
        assert_eq!(
            run(comment_target(&db, lang, slug)).unwrap(),
            None,
            "{lang:?} {slug}"
        );
    }
    // A representative whose own switch is off is found, but closed.
    let (id, open) = run(comment_target(&db, None, "m1")).unwrap().unwrap();
    assert!(!open);
    assert_eq!(id, run(db.find_post("en", "m1")).unwrap().unwrap().id);
    // By language the form is where it was: the prefixed address of an original.
    run(db.put_setting("multilang", "\"by_lang\"", 2)).unwrap();
    assert!(run(comment_target(&db, None, "ban-goc")).unwrap().is_none());
    assert!(
        run(comment_target(&db, Some("vi"), "ban-goc"))
            .unwrap()
            .is_some()
    );
}

/// `/<word>/` is a post with a trailing slash, or (for a language the site lists) its home with
/// the prefix gone; any other word is a 404, never a redirect home.
#[test]
fn language_shaped_words_redirect_only_when_they_are_posts_or_listed_languages() {
    let db = site(true).db;
    let to = |p: &str| get(&db, p);
    // A representative written in another language, with a trailing slash.
    assert_eq!(to("/ban-goc/"), (301, "/ban-goc".to_owned()));
    assert_eq!(to("/m1/"), (301, "/m1".to_owned()));
    assert_eq!(to("/vi/"), (301, "/".to_owned()));
    assert_eq!(to("/vi/page/3"), (301, "/page/3".to_owned()));
    for path in [
        "/zz/",
        "/zz/page/3",
        "/zz/tag/t",
        "/zz/feed.xml",
        "/zz/search",
    ] {
        assert_eq!(
            to(path).0,
            404,
            "{path}: {:?}",
            to(path).1.chars().take(80).collect::<String>()
        );
    }
    // A word that is no language is the plain trailing-slash form: its page, or a 404.
    assert_eq!(to("/hello-world/"), (301, "/hello-world".to_owned()));
    assert_eq!(to("/hello-world").0, 404);
    // A stored redirect still answers where the prefix is no language.
    run(db.put_redirect_raw("/zz", "/m1", 5)).unwrap();
    assert_eq!(to("/zz/"), (301, "/m1".to_owned()));
}

/// A tag, a series and an author used only by an original written in another language: their
/// pages, the indexes and the sitemap all have them, and the post links its plain URLs.
#[test]
fn taxa_of_an_original_in_another_language_exist() {
    let db = site(true).db;
    let page = get(&db, "/ban-goc").1;
    for link in ["/tag/solo-tag", "/series/solo-series", "/author/bob"] {
        assert!(page.contains(&format!("href=\"{link}\"")), "{link}: {page}");
        let (status, html) = get(&db, link);
        assert_eq!(status, 200, "{link}");
        assert!(html.contains("href=\"/ban-goc\""), "{link}");
        assert!(!html.contains("/vi/"), "{link}");
    }
    assert!(get(&db, "/tag").1.contains("href=\"/tag/solo-tag\""));
    assert!(
        get(&db, "/series")
            .1
            .contains("href=\"/series/solo-series\"")
    );
    let map = get(&db, "/sitemap.xml").1;
    for loc in ["/tag/solo-tag", "/series/solo-series", "/author/bob"] {
        assert!(
            map.contains(&format!("https://blog.test{loc}</loc>")),
            "{loc}"
        );
    }
}

/// Renaming an original written in another language: its old address answers one hop to the
/// new one, whichever language the redirect was stored under.
#[test]
fn renaming_an_original_redirects_the_old_plain_url() {
    let f = site(true);
    let id = run(f.db.find_post("vi", "ban-goc")).unwrap().unwrap().id;
    f.save("vi", "ban-goc-moi", 1250, None, PostKind::Post, Some(id));
    assert_eq!(get(&f.db, "/ban-goc"), (301, "/ban-goc-moi".to_owned()));
    assert_eq!(get(&f.db, "/ban-goc-moi").0, 200);
    assert_eq!(get(&f.db, "/vi/ban-goc"), (301, "/ban-goc-moi".to_owned()));
}

/// The footer links Tags and Series when the main language's listing has such an entry, even
/// when the only one belongs to an original written in another language.
#[test]
fn the_footer_counts_the_taxa_of_an_original_in_another_language() {
    let tags = "href=\"/tag\"";
    let series = "href=\"/series\"";
    let bare = build(false, true).db;
    for path in ["/", "/m1", "/ban-goc"] {
        let html = get(&bare, path).1;
        assert!(html.contains(tags) && html.contains(series), "{path}");
    }
    // Without that original there is nothing to link.
    let id = run(bare.find_post("vi", "ban-goc")).unwrap().unwrap().id;
    run(bare.trash_post(id, 9_999_000)).unwrap();
    let html = get(&bare, "/").1;
    assert!(!html.contains(tags) && !html.contains(series), "{html}");
}
