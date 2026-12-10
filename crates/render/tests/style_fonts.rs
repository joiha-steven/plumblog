//! A style choice's own type (`[typography.styles.<option>.<value>]`): the converter writes it
//! under `fonts.by_style`, the renderer uses it while that choice is picked, and a theme that
//! names none renders exactly as before.

mod common;

use common::runtime;
use plumblog_markdown::Rendered;
use plumblog_render::{Body, Link, PageInfo, Post, Site, Theme};
use std::collections::BTreeMap;
use std::path::Path;

fn theme_files() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    let mut out = Vec::new();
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
                out.push((rel, text));
            }
        }
    }
    out
}

fn site() -> Site {
    Site {
        title: "Plum Notes".into(),
        description: "A test blog.".into(),
        default_lang: "en".into(),
        home_url: "/".into(),
        search_url: None,
        feed_url: "/feed.xml".into(),
        rss_url: "/rss.xml".into(),
        json_feed_url: "/feed.json".into(),
        icon_url: "data:,".into(),
        touch_icon_url: None,
        image_url: None,
        author: None,
        footer: "Footer".into(),
        zone: plumblog_render::Zone::UTC,
        sections: Vec::new(),
        day_only: false,
        this_year: None,
        nav: vec![],
        footer_nav: vec![],
        indexes: plumblog_render::SiteIndexes::default(),
        languages: vec![],
        mark_languages: true,
    }
}

fn page(lang: &str) -> PageInfo {
    PageInfo {
        lang: lang.into(),
        canonical: "https://example.com/".into(),
        origin: "https://example.com".into(),
    }
}

/// The manifest without its own per-style type tables (Book's and Magazine's, which sit together
/// just before `[js]`), for tests that bring their own.
fn without_style_tables(t: &str) -> String {
    match (
        t.find("\n# A style choice with its own type"),
        t.find("\n[js]"),
    ) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &t[..a], &t[b..]),
        _ => t.to_owned(),
    }
}

/// Spring with its own style tables replaced by `extra` (a `[typography.styles...]` table).
fn spring_with(extra: &str) -> Vec<(String, String)> {
    theme_files()
        .into_iter()
        .map(|(p, t)| {
            if p == "theme.toml" {
                (p, format!("{}\n{extra}\n", without_style_tables(&t)))
            } else {
                (p, t)
            }
        })
        .collect()
}

fn home(files: &[(String, String)], style: &str) -> String {
    let theme = Theme::load(
        &runtime(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/theme/assets",
    )
    .unwrap();
    let stored = vec![("style".to_owned(), format!("\"{style}\""))];
    theme
        .with_options(&stored, &[])
        .0
        .render(
            &site(),
            &page("en"),
            &Body::Home {
                posts: &[],
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap()
}

/// A second set that writes no font files: a style on it must drop Inter's rules and preloads.
const SYSTEM_WRITER: &str = "[typography.styles.style.writer]\nfont_set = \"system\"\n";

#[test]
fn the_converter_writes_a_whole_block_for_each_style() {
    let src = theme_files()
        .into_iter()
        .find(|(p, _)| p == "theme.toml")
        .unwrap()
        .1;
    let src = format!("{}\n{SYSTEM_WRITER}", without_style_tables(&src));
    let json = plumblog_i18n::toml_to_json(&src).unwrap();
    let out: serde_json::Value =
        serde_json::from_str(&plumblog_render::convert::with_typography(&src, &json).unwrap())
            .unwrap();
    let own = &out["fonts"]["by_style"]["style:writer"];
    assert!(
        own["vars_css"].as_str().unwrap().contains("--ty-font:"),
        "a whole variable block"
    );
    assert!(
        !own["faces_css"].as_str().unwrap().contains("Inter"),
        "the system set ships no Inter"
    );
    assert!(own["preload"].as_array().unwrap().is_empty());
    assert!(
        out["fonts"]["faces_css"]
            .as_str()
            .unwrap()
            .contains("Inter"),
        "the theme's own set is kept"
    );
    // No styles table: no by_style entry at all, so a theme that names none is unchanged.
    let plain = theme_files()
        .into_iter()
        .find(|(p, _)| p == "theme.toml")
        .unwrap()
        .1;
    // Spring itself declares Book's and Magazine's: take them out to see a theme that names none.
    let plain = without_style_tables(&plain);
    let json = plumblog_i18n::toml_to_json(&plain).unwrap();
    let out: serde_json::Value =
        serde_json::from_str(&plumblog_render::convert::with_typography(&plain, &json).unwrap())
            .unwrap();
    assert_eq!(out["fonts"]["by_style"], serde_json::json!({}));
}

#[test]
fn a_picked_style_uses_its_own_faces_variables_and_preloads() {
    let plain = home(&theme_files(), "writer");
    let styled = home(&spring_with(SYSTEM_WRITER), "writer");
    assert!(
        plain.contains("as=\"font\"") && plain.contains("font-family:Inter"),
        "the theme's set"
    );
    assert!(
        !styled.contains("as=\"font\"") && !styled.contains("font-family:Inter"),
        "the style's own set"
    );
    assert_ne!(plain, styled);
}

#[test]
fn a_style_that_is_not_picked_changes_nothing() {
    // The table is for `magazine`; the page is the default `writer`: byte-identical to no table.
    let other = "[typography.styles.style.magazine]\nfont_set = \"system\"\n";
    assert_eq!(
        home(&theme_files(), "writer"),
        home(&spring_with(other), "writer")
    );
}

#[test]
fn a_style_table_the_engine_refuses_is_an_error() {
    let src = |extra: &str| {
        let t = theme_files()
            .into_iter()
            .find(|(p, _)| p == "theme.toml")
            .unwrap()
            .1;
        format!("{}\n{extra}\n", without_style_tables(&t))
    };
    let unknown = src("[typography.styles.style.magazine]\nfont_set = \"nope\"\n");
    assert!(plumblog_render::convert::typography_error(&unknown).is_some());
    let json = plumblog_i18n::toml_to_json(&unknown).unwrap();
    assert!(plumblog_render::convert::with_typography(&unknown, &json).is_err());
    let not_a_table = src("[typography.styles]\nstyle = 3\n");
    let json = plumblog_i18n::toml_to_json(&not_a_table).unwrap();
    assert!(plumblog_render::convert::with_typography(&not_a_table, &json).is_err());
}

#[test]
fn each_style_preloads_only_its_own_fonts() {
    let both = spring_with("[typography.styles.style.magazine]\nfont_set = \"system\"\n");
    let writer = home(&both, "writer");
    let magazine = home(&both, "magazine");
    assert!(
        writer.contains("as=\"font\"") && writer.contains("font-family:Inter"),
        "writer keeps the theme's set"
    );
    assert!(
        !magazine.contains("as=\"font\"") && !magazine.contains("font-family:Inter"),
        "the style that names a system set preloads and loads no font file"
    );
}

#[test]
fn a_style_table_for_a_choice_the_theme_does_not_offer_is_refused() {
    let t = theme_files()
        .into_iter()
        .find(|(p, _)| p == "theme.toml")
        .unwrap()
        .1;
    let typo = format!("{t}\n[typography.styles.style.nope]\nfont_set = \"system\"\n");
    let json = plumblog_i18n::toml_to_json(&typo).unwrap();
    let err = plumblog_render::convert::with_typography(&typo, &json).unwrap_err();
    assert!(err.contains("style:nope"), "{err}");
    let other = format!("{t}\n[typography.styles.layout.wide]\nfont_set = \"system\"\n");
    let json = plumblog_i18n::toml_to_json(&other).unwrap();
    assert!(plumblog_render::convert::with_typography(&other, &json).is_err());
}

fn a_post() -> Post {
    Post {
        url: "/first".into(),
        title: "First".into(),
        lang: "en".into(),
        published_at: 1_772_668_800,
        pinned: false,
        excerpt: None,
        body: Rendered {
            html: "<p>Some words.</p>".into(),
            excerpt: "Some words".into(),
            reading_minutes: 1,
            ..Rendered::default()
        },
        tags: vec![Link {
            name: "rust".into(),
            url: "/tag/rust".into(),
        }],
        cover: None,
        thumb: None,
        media: BTreeMap::default(),
        translations: vec![],
        notices: vec![],
        series: None,
        related: vec![],
        author: None,
        primary_tag: None,
    }
}

/// Every reader page kind the styles touch, rendered with `style` picked.
fn pages(files: &[(String, String)], stored: Option<&str>) -> Vec<String> {
    let theme = Theme::load(
        &runtime(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/theme/assets",
    )
    .unwrap();
    let options: Vec<(String, String)> = stored
        .map(|v| vec![("style".to_owned(), format!("\"{v}\""))])
        .unwrap_or_default();
    let theme = theme.with_options(&options, &[]).0;
    let a = a_post();
    let posts = [&a];
    let link = Link {
        name: "x".into(),
        url: "/x".into(),
    };
    let bodies = [
        Body::Home {
            posts: &posts,
            older_url: None,
            newer_url: None,
            paging: None,
        },
        Body::Post {
            post: &a,
            prev: None,
            next: None,
            comments: None,
        },
        Body::Tag {
            tag: &link,
            posts: &posts,
            older_url: None,
            newer_url: None,
            paging: None,
        },
        Body::Series {
            series: &link,
            description: "d",
            posts: &posts,
            prev_url: None,
            next_url: None,
            parts: None,
        },
        Body::Search {
            query: "first",
            posts: &posts,
            more: false,
        },
        Body::NotFound { recent: &posts },
    ];
    bodies
        .iter()
        .map(|b| theme.render(&site(), &page("en"), b).unwrap())
        .collect()
}

/// Spring with its own style tables replaced by `extra`.
fn spring_offering_magazine(extra: &str) -> Vec<(String, String)> {
    spring_with(extra)
}

#[test]
fn writer_is_byte_identical_on_every_page_kind_whatever_other_styles_carry() {
    let plain = pages(&theme_files(), Some("writer"));
    assert_eq!(plain.len(), 6);
    let with_tables = pages(
        &spring_offering_magazine("[typography.styles.style.magazine]\nfont_set = \"system\"\n"),
        Some("writer"),
    );
    assert_eq!(plain, with_tables);
    // No saved value at all is the default style: the same bytes again.
    assert_eq!(plain, pages(&theme_files(), None));
}

/// Spring as shipped, minus Book's own type table.
fn spring_without_book_table() -> Vec<(String, String)> {
    theme_files()
        .into_iter()
        .map(|(p, t)| {
            if p != "theme.toml" {
                return (p, t);
            }
            let start = t.find("[typography.styles.style.book]").unwrap();
            let end = t[start..].find("\n\n").map_or(t.len(), |e| start + e + 2);
            (p, format!("{}{}", &t[..start], &t[end..]))
        })
        .collect()
}

#[test]
fn offering_book_leaves_writer_byte_identical() {
    // The baseline has no Book table at all, so this proves the table (and the Book files) change
    // nothing for a reader on Writer.
    let without = pages(&spring_without_book_table(), Some("writer"));
    assert_eq!(without.len(), 6);
    assert_eq!(without, pages(&theme_files(), Some("writer")));
}

/// Spring as shipped, minus Magazine's own type table.
fn spring_without_magazine_table() -> Vec<(String, String)> {
    theme_files()
        .into_iter()
        .map(|(p, t)| {
            if p != "theme.toml" {
                return (p, t);
            }
            let start = t.find("[typography.styles.style.magazine]").unwrap();
            let end = t[start..].find("\n\n").map_or(t.len(), |e| start + e + 2);
            (p, format!("{}{}", &t[..start], &t[end..]))
        })
        .collect()
}

#[test]
fn offering_magazine_leaves_writer_and_book_byte_identical() {
    for style in ["writer", "book"] {
        let without = pages(&spring_without_magazine_table(), Some(style));
        assert_eq!(without.len(), 6);
        assert_eq!(without, pages(&theme_files(), Some(style)), "{style}");
    }
}

#[test]
fn a_magazine_page_preloads_only_magazine_faces() {
    let own = plumblog_typography::set_files("magazine").unwrap();
    for page in pages(&theme_files(), Some("magazine")) {
        let preloads: Vec<&str> = page
            .split("<link")
            .filter(|l| l.contains("as=\"font\""))
            .collect();
        assert!(!preloads.is_empty(), "the style's set is preloaded");
        for l in preloads {
            let href = l
                .split("href=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let name = href.strip_prefix("/theme/assets/fonts/").unwrap_or(href);
            assert!(
                own.iter().any(|f| f == name),
                "only Magazine's files: {href}"
            );
        }
        assert!(page.contains("font-family:Fraunces"), "the headline face");
    }
}

#[test]
fn a_book_page_preloads_only_book_faces_and_never_inter() {
    let own = plumblog_typography::set_files("book").unwrap();
    for page in pages(&theme_files(), Some("book")) {
        let preloads: Vec<&str> = page
            .split("<link")
            .filter(|l| l.contains("as=\"font\""))
            .collect();
        for l in preloads {
            let href = l
                .split("href=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let name = href.strip_prefix("/theme/assets/fonts/").unwrap_or(href);
            assert!(own.iter().any(|f| f == name), "only Book's files: {href}");
            assert!(
                name.starts_with("serif-") || name.starts_with("mono-"),
                "{href}"
            );
        }
        assert!(
            !page.contains("font-family:Inter"),
            "no Inter on a Book page"
        );
    }
}

#[test]
fn a_style_with_real_font_files_preloads_only_its_own() {
    // The theme runs the system set (no font files); Magazine brings writer's.
    let theme_on_system: Vec<_> =
        spring_offering_magazine("[typography.styles.style.magazine]\nfont_set = \"writer\"\n")
            .into_iter()
            .map(|(p, t)| {
                (
                    p,
                    t.replacen("font_set = \"writer\"", "font_set = \"system\"", 1),
                )
            })
            .collect();
    for page in pages(&theme_on_system, Some("writer")) {
        assert!(
            !page.contains("as=\"font\"") && !page.contains("Inter"),
            "base is system"
        );
    }
    for page in pages(&theme_on_system, Some("magazine")) {
        let preloads: Vec<&str> = page
            .split("<link")
            .filter(|l| l.contains("as=\"font\""))
            .collect();
        assert!(!preloads.is_empty(), "the style's set is preloaded");
        let own = plumblog_typography::set_files("writer").unwrap();
        for l in preloads {
            let href = l
                .split("href=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let name = href.strip_prefix("/theme/assets/fonts/").unwrap_or(href);
            assert!(own.iter().any(|f| f == name), "only its own files: {href}");
        }
    }
}

#[test]
fn a_saved_style_that_no_longer_exists_falls_back_to_the_themes_fonts() {
    // After a theme update a stored `old` is not a choice any more: the page is the default one,
    // with the theme's fonts, and rendering does not fail.
    let files =
        spring_offering_magazine("[typography.styles.style.magazine]\nfont_set = \"system\"\n");
    assert_eq!(pages(&files, Some("old")), pages(&files, Some("writer")));
}

#[test]
fn style_tables_without_an_engine_or_under_two_options_are_refused_in_words() {
    let t = theme_files()
        .into_iter()
        .find(|(p, _)| p == "theme.toml")
        .unwrap()
        .1;
    let t = without_style_tables(&t);
    let level0 = t.replace(
        "engine = 1\nfont_set = \"writer\"",
        "level0 = 1\nfont = \"Georgia, serif\"\nsize = [18, 20]\nleading = 1.6\nmeasure = 30",
    );
    let src = format!("{level0}\n[typography.styles.style.magazine]\nsize = [20, 22]\n");
    let json = plumblog_i18n::toml_to_json(&src).unwrap();
    let err = plumblog_render::convert::with_typography(&src, &json).unwrap_err();
    assert!(err.contains("typography.error.styles_need_engine"), "{err}");
    let two = format!(
        "{t}\n[typography.styles.style.magazine]\nfont_set = \"system\"\n\n[typography.styles.excerpt_words.9]\nfont_set = \"system\"\n"
    );
    let json = plumblog_i18n::toml_to_json(&two).unwrap();
    let err = plumblog_render::convert::with_typography(&two, &json).unwrap_err();
    assert!(err.contains("typography.error.one_style_option"), "{err}");
}
