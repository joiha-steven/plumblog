//! The language switcher, the not-translated notice and the table of contents, rendered with
//! the real spring theme.

mod common;

use common::runtime;
use plumblog_markdown::{Options, render};
use plumblog_render::{Alternate, Body, PageInfo, Post, Site, SiteLanguage, Theme};
use std::path::Path;

fn theme() -> Theme {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    let mut files = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(text) = std::fs::read_to_string(&p) {
                let rel = p
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((rel, text));
            }
        }
    }
    Theme::load(
        &runtime(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/a",
    )
    .unwrap()
}

fn site(langs: &[&str]) -> Site {
    Site {
        title: "Plum".into(),
        description: String::new(),
        default_lang: "en".into(),
        home_url: "/".into(),
        search_url: None,
        feed_url: "/feed.xml".into(),
        rss_url: "/rss.xml".into(),
        json_feed_url: "/feed.json".into(),
        icon_url: "data:,".into(),
        touch_icon_url: None,
        logo: None,
        logo_dark: None,
        image_url: None,
        author: None,
        footer: String::new(),
        zone: plumblog_render::Zone::UTC,
        day_only: false,
        this_year: None,
        sections: vec![],
        nav: vec![],
        footer_nav: vec![],
        indexes: plumblog_render::SiteIndexes::default(),
        languages: if langs.len() < 2 {
            vec![]
        } else {
            langs
                .iter()
                .map(|l| SiteLanguage {
                    lang: (*l).into(),
                    home_url: if *l == "en" {
                        "/".into()
                    } else {
                        format!("/{l}/")
                    },
                })
                .collect()
        },
        mark_languages: true,
    }
}

fn post(md: &str, lang: &str, title: &str) -> Post {
    Post {
        url: if lang == "en" {
            "/hello".into()
        } else {
            "/vi/xin-chao".into()
        },
        title: title.into(),
        lang: lang.into(),
        published_at: 1_772_668_800,
        pinned: false,
        is_page: false,
        excerpt: None,
        body: render(md, Options::default()),
        tags: vec![],
        primary_tag: None,
        cover: None,
        thumb: None,
        media: std::collections::BTreeMap::default(),
        translations: vec![],
        notices: vec![],
        series: None,
        related: vec![],
        author: None,
    }
}

fn info(lang: &str) -> PageInfo {
    PageInfo {
        lang: lang.into(),
        canonical: "https://x.test/hello".into(),
        origin: "https://x.test".into(),
    }
}

fn show(s: &Site, lang: &str, p: &Post) -> String {
    theme()
        .render(
            s,
            &info(lang),
            &Body::Post {
                post: p,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap()
}

fn alt(lang: &str, url: &str) -> Alternate {
    Alternate {
        lang: lang.into(),
        url: url.into(),
    }
}

#[test]
fn no_switcher_on_a_one_language_site() {
    let html = show(&site(&["en"]), "en", &post("Hi.", "en", "Hello"));
    assert!(!html.contains("class=\"langs\""));
}

#[test]
fn a_post_with_no_translation_links_each_other_language_to_its_notice() {
    let mut p = post("Hi.", "en", "Hello");
    p.notices = vec![alt("vi", "/vi/hello"), alt("fr", "/fr/hello")];
    let html = show(&site(&["en", "vi", "fr"]), "en", &p);
    assert!(html.contains("<span lang=\"en\" aria-current=\"true\">English</span>"));
    assert!(html.contains(
        "<a lang=\"vi\" rel=\"nofollow\" href=\"/vi/hello\">Ti\u{1ebf}ng Vi\u{1ec7}t</a>"
    ));
    assert!(html.contains("<a lang=\"fr\" rel=\"nofollow\" href=\"/fr/hello\">Fran\u{e7}ais</a>"));
    assert!(!html.contains("noindex"), "the original itself is indexed");
}

#[test]
fn a_translated_post_links_to_its_translation_and_others_to_notices() {
    let mut p = post("Hi.", "en", "Hello");
    p.translations = vec![alt("vi", "/vi/xin-chao")];
    p.notices = vec![alt("fr", "/fr/hello")];
    let html = show(&site(&["en", "vi", "fr"]), "en", &p);
    assert!(html.contains("hreflang=\"vi\" href=\"/vi/xin-chao\">"));
    assert!(html.contains("rel=\"nofollow\" href=\"/fr/hello\">"));
    // Seen from the translation: the English original; a post page offers only the languages
    // the post has, so French (no version) is not listed at all.
    let mut v = post("Ch\u{e0}o.", "vi", "Xin ch\u{e0}o");
    v.translations = vec![alt("en", "/hello")];
    let html = show(&site(&["en", "vi", "fr"]), "vi", &v);
    assert!(
        html.contains("<span lang=\"vi\" aria-current=\"true\">Ti\u{1ebf}ng Vi\u{1ec7}t</span>")
    );
    assert!(html.contains("hreflang=\"en\" href=\"/hello\">English"));
    assert!(!html.contains("hreflang=\"fr\""));
    assert!(html.contains("aria-label=\"Ng\u{f4}n ng\u{1eef}\""));
}

#[test]
fn home_pages_link_to_the_other_homes() {
    let alts = [alt("en", "/"), alt("vi", "/vi/"), alt("x-default", "/")];
    let html = theme()
        .render_reporting_with(
            &site(&["en", "vi"]),
            &info("en"),
            &Body::Home {
                posts: &[],
                older_url: None,
                newer_url: None,
                paging: None,
            },
            &alts,
        )
        .unwrap()
        .html;
    assert!(html.contains("hreflang=\"vi\" href=\"/vi/\">Ti\u{1ebf}ng Vi\u{1ec7}t</a>"));
}

#[test]
fn the_notice_page_is_the_original_in_another_languages_chrome() {
    let long = "A very long title that goes on and on and on for a good while and wraps";
    let mut p = post("Hi.", "en", long);
    p.notices = vec![alt("vi", "/vi/hello")];
    p.translations = vec![alt("fr", "/fr/hello")];
    let html = show(&site(&["en", "vi", "fr"]), "vi", &p);
    assert!(html.contains("<html lang=\"vi\""));
    assert!(html.contains("<article lang=\"en\">"));
    assert!(html.contains("B\u{e0}i n\u{e0}y ch\u{1b0}a \u{111}\u{1b0}\u{1ee3}c d\u{1ecb}ch sang Ti\u{1ebf}ng Vi\u{1ec7}t. \u{110}ang hi\u{1ec3}n th\u{1ecb} b\u{1ea3}n g\u{1ed1}c."));
    assert!(html.contains("<meta name=\"robots\" content=\"noindex\">"));
    assert!(html.contains("<link rel=\"canonical\" href=\"https://x.test/hello\">"));
    assert!(
        !html.contains("rel=\"alternate\" hreflang"),
        "a notice page is no language version"
    );
    assert!(
        html.contains("<span lang=\"vi\" aria-current=\"true\">Ti\u{1ebf}ng Vi\u{1ec7}t</span>")
    );
    assert!(html.contains("hreflang=\"en\" href=\"/hello\">English"));
    // French has no locale in the theme: English chrome, the language by its own name.
    let en = show(&site(&["en", "fr"]), "fr", &post("Hi.", "en", "Hello"));
    assert!(en.contains("Not translated into Fran\u{e7}ais yet. Showing the original."));
}

#[test]
fn the_toc_is_hidden_under_three_headings() {
    let two = post("## One\n\ntext\n\n## Two\n\ntext", "en", "T");
    assert!(!show(&site(&["en"]), "en", &two).contains("class=\"toc\""));
    let none = post("Just text.", "en", "T");
    assert!(!show(&site(&["en"]), "en", &none).contains("class=\"toc\""));
}

#[test]
fn the_toc_lists_headings_with_anchors_that_exist_in_the_body() {
    let p = post(
        "## One\n\ntext\n\n### One A\n\ntext\n\n## Two\n\ntext\n",
        "en",
        "T",
    );
    let html = show(&site(&["en"]), "en", &p);
    assert!(html.contains("<nav class=\"toc\" aria-labelledby=\"toc_title\">"));
    assert!(html.contains("<h2 id=\"toc_title\">Contents</h2>"));
    assert_eq!(p.body.toc.len(), 3);
    for e in &p.body.toc {
        assert!(
            html.contains(&format!("<a href=\"#{}\">{}</a>", e.id, e.text)),
            "link {}",
            e.id
        );
        assert!(
            html.contains(&format!("<h{} id=\"{}\"", e.level, e.id)),
            "anchor {}",
            e.id
        );
    }
    // The 3 nests under its 2, and the whole list comes before the body.
    let one = html.find("<a href=\"#one\">").unwrap();
    let nested = html.find("<a href=\"#one-a\">").unwrap();
    let two = html.find("<a href=\"#two\">").unwrap();
    assert!(one < nested && nested < two);
    assert!(html.find("class=\"toc\"").unwrap() < html.find("class=\"prose\"").unwrap());
}

#[test]
fn vietnamese_headings_keep_their_marks_in_the_toc_and_the_anchors_match() {
    let md = "## B\u{1eaf}t \u{111}\u{1ea7}u\n\nx\n\n## \u{110}\u{1b0}\u{1edd}ng \u{111}i\n\nx\n\n### Ghi ch\u{fa} nh\u{1ecf}\n\nx\n";
    let p = post(md, "vi", "M\u{1ed9}t ti\u{ea}u \u{111}\u{1ec1}");
    let html = show(&site(&["vi"]), "vi", &p);
    assert!(html.contains("<h2 id=\"toc_title\">M\u{1ee5}c l\u{1ee5}c</h2>"));
    for e in &p.body.toc {
        assert!(html.contains(&format!("<a href=\"#{}\">{}</a>", e.id, e.text)));
        assert!(html.contains(&format!("id=\"{}\"", e.id)));
    }
    assert!(html.contains(">\u{110}\u{1b0}\u{1edd}ng \u{111}i</a>"));
}

#[test]
fn the_notice_page_marks_the_themes_own_words_with_the_page_language() {
    let md = "## One\n\nx\n\n## Two\n\ny\n\n## Three\n\nz\n";
    let p = post(md, "en", "T");
    let html = show(&site(&["en", "vi"]), "vi", &p);
    assert!(html.contains("<nav class=\"toc\" aria-labelledby=\"toc_title\">"));
    assert!(html.contains("<h2 id=\"toc_title\" lang=\"vi\">"));
    assert!(html.contains("<span lang=\"vi\">1 ph\u{fa}t \u{111}\u{1ecd}c</span>"));
    // On a post in its own language nothing is overridden.
    let own = show(&site(&["en", "vi"]), "en", &p);
    assert!(own.contains("<nav class=\"toc\" aria-labelledby=\"toc_title\">"));
    assert!(own.contains("<span>1 min read</span>"));
}

#[test]
fn no_two_elements_share_an_id_even_with_headings_named_like_the_page() {
    use plumblog_render::{CommentItem, Comments};
    let md = "## TOC title\n\nx\n\n## Comments\n\nx\n\n## Comments title\n\nx\n\n## C12\n\nx\n\n## Main\n\nx\n\n## C name\n\nx\n\n## C body\n\nx\n\n## Search panel\n\nx\n\n## Search q\n\nx\n";
    let p = post(md, "en", "T");
    let comments = Comments {
        open: true,
        items: vec![CommentItem {
            id: 12,
            author: "A".into(),
            owner: false,
            created_at: 1_772_668_800,
            html: "<p>hi</p>".into(),
            edited: false,
            reply_to: String::new(),
            replies: Vec::new(),
        }],
        count: 1,
        action_url: "/hello/comments".into(),
        turnstile_key: String::new(),
        subscribe: false,
        max_length: 5000,
        name_max_length: 60,
        max_links: 30,
        more: false,
        page: 1,
        older_url: String::new(),
        newer_url: String::new(),
    };
    let html = theme()
        .render(
            &site(&["en"]),
            &info("en"),
            &Body::Post {
                post: &p,
                prev: None,
                next: None,
                comments: Some(&comments),
            },
        )
        .unwrap();
    let mut seen = std::collections::HashSet::new();
    for part in html.split(" id=\"").skip(1) {
        let id = part.split('"').next().unwrap();
        assert!(seen.insert(id.to_owned()), "duplicate id {id}");
    }
    // Every contents link still lands on its own heading.
    for e in &p.body.toc {
        assert!(html.contains(&format!("<h2 id=\"{}\"", e.id)), "{}", e.id);
        assert!(html.contains(&format!("href=\"#{}\"", e.id)));
    }
    assert!(html.contains("aria-labelledby=\"toc_title\""));
    assert!(html.contains("aria-labelledby=\"comments_title\""));
}

#[test]
fn the_notice_page_preloads_the_fonts_of_the_originals_language() {
    // A Vietnamese original under English chrome: its letters must not swap in late.
    let vi = post("Ch\u{e0}o.", "vi", "Xin ch\u{e0}o");
    let html = show(&site(&["vi", "en"]), "en", &vi);
    assert_eq!(
        html.matches("inter-vietnamese.woff2\" as=\"font\"").count(),
        1,
        "preloaded once"
    );
    // An English page of an English post has no reason to.
    let en = show(&site(&["vi", "en"]), "en", &post("Hi.", "en", "Hi"));
    assert!(!en.contains("inter-vietnamese.woff2\" as=\"font\""));
}

#[test]
fn only_links_to_real_versions_carry_hreflang() {
    let mut p = post("Hi.", "en", "Hello");
    p.translations = vec![alt("vi", "/vi/xin-chao")];
    p.notices = vec![alt("fr", "/fr/hello")];
    let html = show(&site(&["en", "vi", "fr"]), "en", &p);
    assert!(html.contains("<a lang=\"vi\" hreflang=\"vi\" href=\"/vi/xin-chao\">"));
    assert!(html.contains("<a lang=\"fr\" rel=\"nofollow\" href=\"/fr/hello\">"));
    assert!(
        !html.contains("hreflang=\"fr\""),
        "a notice page is no French version"
    );
}

#[test]
fn the_notice_page_dates_and_labels_follow_the_chrome_language() {
    use plumblog_render::{CommentItem, Comments};
    let p = post("## A\n\nx\n", "vi", "Xin ch\u{e0}o");
    let c = Comments {
        open: true,
        items: vec![CommentItem {
            id: 3,
            author: "A".into(),
            owner: false,
            created_at: 1_772_668_800,
            html: "<p>hi</p>".into(),
            edited: false,
            reply_to: String::new(),
            replies: Vec::new(),
        }],
        count: 1,
        action_url: "/vi/xin-chao/comments".into(),
        turnstile_key: String::new(),
        subscribe: false,
        max_length: 5000,
        name_max_length: 60,
        max_links: 30,
        more: false,
        page: 1,
        older_url: String::new(),
        newer_url: String::new(),
    };
    let html = theme()
        .render(
            &site(&["en", "vi"]),
            &info("en"),
            &Body::Post {
                post: &p,
                prev: None,
                next: None,
                comments: Some(&c),
            },
        )
        .unwrap();
    // English chrome: the English date (post and comment), the body keeps the original's lang.
    assert!(html.contains("<html lang=\"en\""));
    assert!(html.contains("<article lang=\"vi\">"));
    assert_eq!(
        html.matches("Mar 5, 2026").count(),
        2,
        "post date and comment date"
    );
    assert!(!html.contains("thg"), "no Vietnamese month");
    // Under Vietnamese chrome the same page dates in Vietnamese.
    let vi = theme()
        .render(
            &site(&["en", "vi"]),
            &info("vi"),
            &Body::Post {
                post: &post("x", "en", "T"),
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert!(vi.contains("thg"));
}

#[test]
fn the_vietnamese_notice_names_the_language() {
    let html = show(&site(&["en", "vi", "fr"]), "vi", &post("Hi.", "en", "T"));
    assert!(
        html.contains(
            "ch\u{1b0}a \u{111}\u{1b0}\u{1ee3}c d\u{1ecb}ch sang Ti\u{1ebf}ng Vi\u{1ec7}t."
        )
    );
}
