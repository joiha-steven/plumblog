//! Spring's date styles (theme option `date_style`) and its language chips, rendered with the real
//! theme: each style in several languages, the admin's example in each choice's label, and the
//! chips for a post in one, two and three languages.

mod common;

use common::runtime;
use plumblog_i18n::key;
use plumblog_markdown::Rendered;
use plumblog_render::{Alternate, Body, PageInfo, Post, Site, Theme};
use std::path::Path;

/// 2026-04-18 12:00 UTC: one day in every zone the tests use.
const APRIL_18: i64 = 1_776_513_600;

fn theme(options: &[(&str, &str)]) -> Theme {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    let mut files = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(text) = std::fs::read_to_string(&p) {
                let rel = p.strip_prefix(&root).unwrap().to_string_lossy();
                files.push((rel.replace('\\', "/"), text));
            }
        }
    }
    let theme = Theme::load(&runtime(files), None, Vec::new(), "/a").unwrap();
    let stored: Vec<(String, String)> = options
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    theme.with_options(&stored, &[]).0
}

fn site() -> Site {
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
        languages: vec![],
        mark_languages: true,
    }
}

/// A post in `lang` with a translation in each of `others`.
fn post(lang: &str, slug: &str, others: &[&str]) -> Post {
    Post {
        url: format!("/{slug}"),
        title: format!("Title {slug}"),
        lang: lang.into(),
        published_at: APRIL_18,
        pinned: false,
        is_page: false,
        excerpt: None,
        body: Rendered {
            html: "<p>Words.</p>".into(),
            excerpt: "Words.".into(),
            reading_minutes: 1,
            ..Rendered::default()
        },
        tags: vec![],
        primary_tag: None,
        cover: None,
        thumb: None,
        media: std::collections::BTreeMap::default(),
        translations: others
            .iter()
            .map(|l| Alternate {
                lang: (*l).into(),
                url: format!("/{l}/{slug}"),
            })
            .collect(),
        notices: vec![],
        series: None,
        related: vec![],
        author: None,
    }
}

fn page(lang: &str) -> PageInfo {
    PageInfo {
        lang: lang.into(),
        canonical: "https://example.com/".into(),
        origin: "https://example.com".into(),
    }
}

fn home(theme: &Theme, lang: &str, posts: &[&Post]) -> String {
    let body = Body::Home {
        posts,
        older_url: None,
        newer_url: None,
        paging: None,
    };
    theme.render(&site(), &page(lang), &body).unwrap()
}

/// The text of the first `<time datetime="2026-04-18">` on the page.
fn shown_date(html: &str) -> String {
    let open = "<time datetime=\"2026-04-18\">";
    let at = html.find(open).expect("a dated row") + open.len();
    html[at..at + html[at..].find("</time>").unwrap()].to_owned()
}

#[test]
fn each_style_reads_as_the_language_writes_dates() {
    let cases = [
        ("en", ["April 18, 2026", "Apr 18, 2026", "2026-04-18"]),
        (
            "vi",
            ["18 th\u{e1}ng 4, 2026", "18 thg 4, 2026", "2026-04-18"],
        ),
        (
            "zh-hans",
            [
                "2026\u{5e74}4\u{6708}18\u{65e5}",
                "2026\u{5e74}4\u{6708}18\u{65e5}",
                "2026-04-18",
            ],
        ),
        (
            "zh-hant",
            [
                "2026\u{5e74}4\u{6708}18\u{65e5}",
                "2026\u{5e74}4\u{6708}18\u{65e5}",
                "2026-04-18",
            ],
        ),
        ("es", ["18 de abril de 2026", "18 abr 2026", "2026-04-18"]),
        (
            "ja",
            [
                "2026\u{5e74}4\u{6708}18\u{65e5}",
                "2026\u{5e74}4\u{6708}18\u{65e5}",
                "2026-04-18",
            ],
        ),
        (
            "ko",
            [
                "2026\u{b144} 4\u{c6d4} 18\u{c77c}",
                "2026\u{b144} 4\u{c6d4} 18\u{c77c}",
                "2026-04-18",
            ],
        ),
    ];
    for (lang, want) in cases {
        let p = post(lang, "a", &[]);
        for (style, want) in ["full", "medium", "short"].iter().zip(want) {
            let t = theme(&[("date_style", &format!("\"{style}\""))]);
            assert_eq!(shown_date(&home(&t, lang, &[&p])), want, "{lang} {style}");
        }
        // No stored value is the medium style, the only form before the option.
        let medium = shown_date(&home(&theme(&[]), lang, &[&p]));
        assert_eq!(medium, want[1], "{lang} default");
    }
}

/// The admin shows each choice with an example; the example must be what the choice renders, in
/// every language the theme ships.
#[test]
fn each_choice_label_shows_the_date_it_renders() {
    let labels = [
        ("full", key!("options.date_style_full")),
        ("medium", key!("options.date_style_medium")),
        ("short", key!("options.date_style_short")),
    ];
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring/locales");
    let mut langs: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter_map(|p| Some(p.file_name()?.to_str()?.strip_suffix(".toml")?.to_owned()))
        .collect();
    langs.sort();
    assert!(langs.len() >= 7, "{langs:?}");
    for lang in &langs {
        let p = post(lang, "a", &[]);
        for (style, label) in labels {
            let t = theme(&[("date_style", &format!("\"{style}\""))]);
            let shown = shown_date(&home(&t, lang, &[&p]));
            let text = t.text(lang, label, &[]);
            assert!(
                text.contains(&shown),
                "{lang} {style}: {text:?} lacks {shown:?}"
            );
        }
    }
}

#[test]
fn the_date_column_follows_the_style() {
    // The writer list's column (`--date-w`; a style's own `ol.posts` outranks writer.css's
    // `.posts`) fits each style's longest shipped date; only full lets a longer one wrap.
    let column = |style: &str| {
        let t = theme(&[("date_style", &format!("\"{style}\""))]);
        let css = t.css();
        let at = css
            .find("ol.posts{--date-w:")
            .or_else(|| css.find(".posts{--date-w:"))
            .expect("a date column");
        let at = at + css[at..].find(':').unwrap() + 1;
        let width = css[at..at + css[at..].find(['}', ';']).unwrap()].to_owned();
        (
            width,
            css.contains("time{margin-inline-end:0;white-space:normal}"),
        )
    };
    assert_eq!(
        column("medium"),
        ("calc(var(--t-xs) * 9)".to_owned(), false)
    );
    assert_eq!(
        column("full"),
        ("calc(var(--t-xs) * 11.2)".to_owned(), true)
    );
    assert_eq!(column("short"), ("calc(var(--t-xs) * 6)".to_owned(), false));
}

/// The chip group after one list row, or `None` when the row has none.
fn chips_after(html: &str, slug: &str) -> Option<String> {
    let row = html.find(&format!("href=\"/{slug}\""))?;
    let end = row + html[row..].find("</li>")?;
    let group = html[row..end].find("<p class=\"lang-chips\">")?;
    Some(html[row + group..end].to_owned())
}

#[test]
fn a_row_shows_only_the_other_languages_as_chips() {
    let t = theme(&[]);
    let one = post("en", "one", &[]);
    let two = post("en", "two", &["vi"]);
    let three = post("en", "three", &["vi", "zh-hant"]);
    let html = home(&t, "en", &[&one, &two, &three]);
    assert_eq!(chips_after(&html, "one"), None, "one language: nothing");
    assert_eq!(html.matches("class=\"lang-chips\"").count(), 2);
    let two = chips_after(&html, "two").unwrap();
    assert_eq!(two.matches("<a ").count(), 1);
    assert!(
        two.contains(
            "<a href=\"/vi/two\" hreflang=\"vi\"><span aria-hidden=\"true\" lang=\"vi\">VI</span>\
             <span class=\"vh\">Also in: <span lang=\"vi\">Ti\u{1ebf}ng Vi\u{1ec7}t</span></span></a>"
        ),
        "{two}"
    );
    let three = chips_after(&html, "three").unwrap();
    assert_eq!(three.matches("<a ").count(), 2);
    assert!(three.contains("href=\"/zh-hant/three\" hreflang=\"zh-hant\""));
    assert!(three.contains("lang=\"zh-hant\">\u{7e41}\u{4e2d}</span>"));
    assert!(
        three.contains("Also in: <span lang=\"zh-hant\">\u{7e41}\u{9ad4}\u{4e2d}\u{6587}</span>")
    );
    // The shown language is never a chip, and no chip sits inside the row's own link.
    assert!(
        !html.contains(">EN</span>"),
        "the current language is not shown"
    );
    for row in html.split("<a class=\"entry").skip(1) {
        let link = &row[..row.find("</a>").unwrap()];
        assert!(!link.contains("lang-chips") && !link.contains("Also in"));
    }
}

#[test]
fn chip_names_follow_the_page_language() {
    let t = theme(&[]);
    let p = post("vi", "bai", &["en"]);
    let html = home(&t, "vi", &[&p]);
    let chips = chips_after(&html, "bai").unwrap();
    assert!(
        chips.contains(
            "<span aria-hidden=\"true\" lang=\"en\">EN</span><span class=\"vh\">C\u{169}ng c\u{f3} b\u{1eb1}ng: \
             <span lang=\"en\">English</span></span>"
        ),
        "{chips}"
    );
}

#[test]
fn a_post_page_ends_its_meta_line_with_the_other_languages() {
    let t = theme(&[]);
    let render = |p: &Post| {
        let body = Body::Post {
            post: p,
            prev: None,
            next: None,
            comments: None,
        };
        t.render(&site(), &page("en"), &body).unwrap()
    };
    let html = render(&post("en", "p", &["vi", "ja"]));
    let start = html
        .find("<span class=\"lang-chips\">")
        .expect("chips in the meta line");
    let group = &html[start..start + html[start..].find("</span></a></span>").unwrap()];
    assert_eq!(group.matches("<a ").count(), 2);
    assert!(group.contains("hreflang=\"ja\"") && group.contains("hreflang=\"vi\""));
    assert!(!group.contains("hreflang=\"en\"") && !html.contains("aria-current=\"true\">EN"));
    assert!(!render(&post("en", "solo", &[])).contains("class=\"lang-chips\""));
}

/// Spring's home in `lang` with the site's stored current year `this_year`.
fn home_in(theme: &Theme, lang: &str, this_year: Option<i32>) -> String {
    let p = post(lang, "a", &[]);
    let body = Body::Home {
        posts: &[&p],
        older_url: None,
        newer_url: None,
        paging: None,
    };
    let site = Site {
        this_year,
        ..site()
    };
    shown_date(&theme.render(&site, &page(lang), &body).unwrap())
}

#[test]
fn the_year_drops_only_for_the_stored_current_year_with_the_toggle_on() {
    let on = theme(&[("date_hide_year", "true")]);
    assert_eq!(home_in(&on, "en", Some(2026)), "Apr 18");
    // New Year: the daily job stores 2027 (or none, for the days around it), and the change of
    // setting is a new content version, so no cached page keeps "Apr 18" into 2027.
    assert_eq!(home_in(&on, "en", Some(2027)), "Apr 18, 2026");
    assert_eq!(home_in(&on, "en", None), "Apr 18, 2026");
    // Off (the default) keeps every year, whatever is stored.
    assert_eq!(home_in(&theme(&[]), "en", Some(2026)), "Apr 18, 2026");
    let off = theme(&[("date_hide_year", "false")]);
    assert_eq!(home_in(&off, "en", Some(2026)), "Apr 18, 2026");
}

#[test]
fn each_style_has_a_form_without_the_year() {
    let cases = [
        ("en", ["April 18", "Apr 18", "04-18"]),
        ("vi", ["18 th\u{e1}ng 4", "18 thg 4", "04-18"]),
        (
            "zh-hant",
            ["4\u{6708}18\u{65e5}", "4\u{6708}18\u{65e5}", "04-18"],
        ),
    ];
    for (lang, want) in cases {
        for (style, want) in ["\"full\"", "\"medium\"", "\"short\""].iter().zip(want) {
            let t = theme(&[("date_style", style), ("date_hide_year", "true")]);
            assert_eq!(home_in(&t, lang, Some(2026)), want, "{lang} {style}");
        }
    }
}
