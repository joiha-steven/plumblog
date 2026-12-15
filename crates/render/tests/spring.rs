//! Renders every page kind with the real spring theme, so a template or locale change that
//! breaks a page fails here before it reaches the Worker.

mod common;
mod css_cap;
mod list_css;
mod page_date;
mod paging;
mod rtl;
mod sections;

use common::runtime;
use plumblog_markdown::Rendered;
use plumblog_render::{
    Alternate, Body, CommentItem, Comments, Image, ImageSource, ImageVariant, Link, PageInfo, Post,
    PostImage, Site, Theme, ThemeFiles,
};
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

/// The theme's manifest without its per-style type tables, for tests that remove the engine.
fn without_style_types(t: &str) -> String {
    match (
        t.find("\n# A style choice with its own type"),
        t.find("\n[js]"),
    ) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &t[..a], &t[b..]),
        _ => t.to_owned(),
    }
}

fn load(files: &[(String, String)], chosen: &BTreeMap<String, serde_json::Value>) -> Theme {
    let theme = Theme::load(
        &runtime(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/theme/assets",
    )
    .unwrap();
    // Stored values are JSON, as the store keeps them.
    let stored: Vec<(String, String)> = chosen
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::to_string(v).unwrap()))
        .collect();
    theme.with_options(&stored, &[]).0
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
        logo: None,
        logo_dark: None,
        image_url: None,
        author: None,
        footer: "Footer".into(),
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

fn post(slug: &str, title: &str, at: i64, pinned: bool) -> Post {
    Post {
        url: format!("/{slug}"),
        title: title.into(),
        lang: "en".into(),
        published_at: at,
        pinned,
        is_page: false,
        excerpt: None,
        body: Rendered {
            html: "<p>Some words <em>here</em> &amp; there.</p>".into(),
            excerpt: "Some words here and there for the excerpt".into(),
            reading_minutes: 1,
            ..Rendered::default()
        },
        tags: vec![Link {
            name: "rust".into(),
            url: "/tag/rust".into(),
        }],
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

fn page(lang: &str) -> PageInfo {
    PageInfo {
        lang: lang.into(),
        canonical: "https://example.com/".into(),
        origin: "https://example.com".into(),
    }
}

#[test]
fn every_page_kind_renders() {
    let files = theme_files();
    let theme = load(&files, &BTreeMap::new());
    let a = post("first", "First <post>", 1_772_668_800, false);
    let b = post("second", "Second", 1_740_000_000, true);
    let posts = [&a, &b];

    let home = theme
        .render(
            &site(),
            &page("en"),
            &Body::Home {
                posts: &posts,
                older_url: Some("/page/2".into()),
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(home.starts_with("<!doctype html>"));
    assert!(home.contains("<title>Plum Notes</title>"));
    assert!(home.contains("First &lt;post&gt;"), "titles are escaped");
    assert!(home.contains("Mar 5, 2026"), "date uses the theme locale");
    assert!(home.contains("href=\"/page/2\" rel=\"next\">Older posts"));
    assert!(home.contains("class=\"posts pinned\""));
    assert!(home.contains("/theme/assets/fonts/inter-latin.woff2"));
    assert!(home.contains("--c-accent:light-dark(#8a2d6f,#d898c8)"));
    assert!(!home.contains("{{"), "no unrendered template syntax");

    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: &a,
                prev: Some(&b),
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert!(html.contains("<title>First &lt;post&gt; - Plum Notes</title>"));
    assert!(
        html.contains("<p>Some words <em>here</em> &amp; there.</p>"),
        "post HTML is not re-escaped"
    );
    assert!(html.contains("1 min read"));
    assert!(html.contains("href=\"/tag/rust\" rel=\"tag\">#rust"));
    assert!(html.contains("Some words here and there for the excerpt"));

    let tag = Link {
        name: "rust".into(),
        url: "/tag/rust".into(),
    };
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Tag {
                tag: &tag,
                posts: &posts,
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(html.contains("<h1 class=\"list-title\">#rust</h1>"));

    let years = vec![
        Link {
            name: "2026".into(),
            url: "/archive/2026".into(),
        },
        Link {
            name: "2025".into(),
            url: "/archive/2025".into(),
        },
    ];
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Archive {
                year: 2026,
                posts: &posts[..1],
                years,
                older_url: Some("/archive/2026/page/2".into()),
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(html.contains("Posts from 2026"));
    assert!(html.contains("href=\"/archive/2026\" aria-current=\"page\""));
    assert!(html.contains("href=\"/archive/2026/page/2\" rel=\"next\">Older posts"));

    let html = theme
        .render(&site(), &page("vi"), &Body::NotFound { recent: &posts })
        .unwrap();
    assert!(html.contains("<html lang=\"vi\""));
    assert!(html.contains("Kh\u{f4}ng t\u{ec}m th\u{1ea5}y trang"));
    assert!(html.contains("noindex"));
    // Fonts for the page language are preloaded too.
    assert!(html.contains("inter-vietnamese.woff2\" as=\"font\""));
}

#[test]
fn options_come_from_declarations_and_owner_values() {
    let files = theme_files();
    let defaults = load(&files, &BTreeMap::new());
    let mut chosen = BTreeMap::new();
    chosen.insert(
        "accent".to_owned(),
        serde_json::json!({ "light": "#123456", "dark": "#abcdef" }),
    );
    // On the step of 5 that theme.toml declares.
    chosen.insert("excerpt_words".to_owned(), serde_json::json!(5));
    // Not a declared choice: falls back to the default style instead of breaking the site.
    chosen.insert("style".to_owned(), serde_json::json!("gone"));
    let custom = load(&files, &chosen);
    assert!(
        custom
            .css()
            .contains("--c-accent:light-dark(#123456,#abcdef)")
    );
    assert_eq!(
        defaults.css(),
        custom.css().replace("#123456,#abcdef", "#8a2d6f,#d898c8")
    );

    let a = post("first", "First", 0, false);
    let html = custom
        .render(
            &site(),
            &page("en"),
            &Body::Home {
                posts: &[&a],
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(html.contains("<p class=\"excerpt\">Some words here and there\u{2026}</p>"));
}

fn load_width(value: serde_json::Value) -> Theme {
    let mut chosen = BTreeMap::new();
    chosen.insert("width".to_owned(), value);
    load(&theme_files(), &chosen)
}

/// The width sheet as it lands in the page for a column of `px`.
fn width_sheet(px: u32) -> String {
    format!(":root{{--measure:{px}px}}")
}

#[test]
fn an_unknown_or_out_of_range_width_uses_the_default_and_is_reported_once() {
    let files = theme_files();
    let theme = Theme::load(
        &runtime(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/theme/assets",
    )
    .unwrap();
    let default_css = load(&files, &BTreeMap::new()).css().to_owned();
    // Old choice values (a backup from before the number), out of range, fractional, wrong type.
    for stored in [
        "\"huge\"", "\"wide\"", "\"900\"", "479", "1281", "600.5", "true",
    ] {
        let stored = [("width".to_owned(), stored.to_owned())];
        let (theme, problems) = theme.with_options(&stored, &[]);
        let lines: Vec<_> = problems
            .iter()
            .filter(|p| p.starts_with("option.invalid") && p.contains("key=width"))
            .collect();
        assert_eq!(lines.len(), 1, "{stored:?}: {problems:?}");
        assert_eq!(theme.css(), default_css, "{stored:?}");
    }
    let (_, none) = theme.with_options(&[], &[]);
    assert!(none.is_empty(), "{none:?}");
}

#[test]
fn width_sheet_follows_the_style_and_the_default_adds_none() {
    let unset = load(&theme_files(), &BTreeMap::new());
    assert!(!unset.css().contains("--measure:608px"));
    for px in [480, 900, 1280] {
        let css = load_width(serde_json::json!(px)).css().to_owned();
        let at = css
            .rfind(&width_sheet(px))
            .unwrap_or_else(|| panic!("{px}: no sheet in ...{}", &css[css.len() - 400..]));
        // The style sheet comes first, so a style that sets its own --measure loses to width.
        let writer = css.find(".wrap").expect("style.css is in");
        assert!(writer < at, "{px}: width sheet is not after style.css");
        // The sidenote fallback is filled in too: no placeholder reaches a reader.
        assert!(
            !css.contains("{value}"),
            "{px}: placeholder left in the css"
        );
        assert!(
            css.contains(&format!("{px}px + ")),
            "{px}: media queries use the width"
        );
    }
}

/// The header logo height (#logo-size): 0 ships nothing; a value ships the sheet after the style,
/// filled in for both the row and the phone cap; anything outside 0..=160 or fractional is refused.
#[test]
fn logo_height_ships_its_sheet_only_when_set_and_refuses_bad_values() {
    let files = theme_files();
    let unset = load(&files, &BTreeMap::new());
    let mut chosen = BTreeMap::new();
    chosen.insert("logo_height".to_owned(), serde_json::json!(0));
    assert_eq!(load(&files, &chosen).css(), unset.css(), "0 is the default");
    assert!(!unset.css().contains(".site-logo{height:"));
    chosen.insert("logo_height".to_owned(), serde_json::json!(72));
    let css = load(&files, &chosen).css().to_owned();
    assert!(
        css.contains(".site-logo{height:72px;max-width:100%}"),
        "{css}"
    );
    assert!(css.contains("height:min(72px,3.5rem)"), "phone cap");
    // `height:auto` drops the styles' own height, so the link keeps its tap target itself:
    // writer and magazine have no min-height of their own (a 16 px logo made a 16 px link).
    assert!(
        css.contains(".site-head .has-logo{height:auto;min-height:var(--tap)}"),
        "the logo link loses its tap target"
    );
    assert!(!css.contains("{value}"), "placeholder left in the css");
    let style = css.find(".wrap").expect("style.css is in");
    assert!(style < css.find(".site-logo{height:72px").unwrap());
    let theme = Theme::load(
        &runtime(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/theme/assets",
    )
    .unwrap();
    for stored in ["-1", "161", "48.5", "\"big\"", "true"] {
        let stored = [("logo_height".to_owned(), stored.to_owned())];
        let (theme, problems) = theme.with_options(&stored, &[]);
        assert_eq!(
            problems
                .iter()
                .filter(|p| p.starts_with("option.invalid") && p.contains("key=logo_height"))
                .count(),
            1,
            "{stored:?}: {problems:?}"
        );
        assert_eq!(theme.css(), unset.css(), "{stored:?} falls back");
    }
}

#[test]
fn the_default_width_is_byte_identical_to_unset() {
    let unset = load(&theme_files(), &BTreeMap::new());
    let default = load_width(serde_json::json!(608));
    assert_eq!(default.css(), unset.css());
    let a = post("first", "First", 0, false);
    for body in [
        Body::Home {
            posts: &[&a],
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
    ] {
        assert_eq!(
            default.render(&site(), &page("en"), &body).unwrap(),
            unset.render(&site(), &page("en"), &body).unwrap()
        );
    }
}

#[test]
fn width_wins_over_a_style_that_sets_its_own_measure() {
    // A style sheet that sets its own --measure (31 x fs; none ships one today, so magazine.css is
    // swapped for such a sheet here); the chosen width must come after it in the cascade, and the
    // default width keeps the style's own measure.
    let files: Vec<(String, String)> = theme_files()
        .into_iter()
        .map(|(path, text)| {
            let text = if path == "styles/magazine.css" {
                ":root { --measure: calc(31 * var(--fs)); }".to_owned()
            } else {
                text
            };
            (path, text)
        })
        .collect();
    let magazine = "--measure:calc(31 * var(--fs))";
    for (width, own) in [(900, Some(width_sheet(900))), (608, None)] {
        let mut chosen = BTreeMap::new();
        chosen.insert("style".to_owned(), serde_json::json!("magazine"));
        chosen.insert("width".to_owned(), serde_json::json!(width));
        let theme = load(&files, &chosen);
        let css = theme.css();
        let style_at = css.rfind(magazine).expect("magazine.css is in");
        if let Some(sheet) = own {
            let width_at = css.rfind(&sheet).expect("width sheet is in");
            assert!(
                style_at < width_at,
                "{width}: magazine's --measure comes after the width sheet"
            );
        } else {
            let mut magazine_only = BTreeMap::new();
            magazine_only.insert("style".to_owned(), serde_json::json!("magazine"));
            assert_eq!(
                css,
                load(&files, &magazine_only).css(),
                "{width}: a width sheet shipped"
            );
        }
    }
}

#[test]
fn width_sets_the_images_sizes_and_the_default_keeps_the_themes() {
    let mut p = post("pics", "Pics", 1_790_942_400, false);
    p.body.html =
        "<p><img src=\"/media/3/cat.jpg\" alt=\"Cat\" loading=\"lazy\" decoding=\"async\"></p>"
            .into();
    p.media.insert(
        3,
        PostImage {
            name: "cat.jpg".into(),
            width: 1200,
            height: 800,
            variants: vec![ImageVariant {
                name: "480-a.avif".into(),
                mime: "image/avif".into(),
                width: 480,
            }],
            video: false,
        },
    );
    p.cover = Some(Image {
        src: "/media/9/cover.jpg".into(),
        srcset: None,
        width: 1600,
        height: 900,
        alt: "Cover".into(),
        sources: vec![ImageSource {
            mime: "image/avif".into(),
            srcset: "/media/9/480-a.avif 480w".into(),
        }],
    });
    let theme_sizes = "(min-width: 42rem) 38rem, calc(100vw - 2rem)";
    let wide = "(min-width: calc(900px + 4rem)) 900px, calc(100vw - 2rem)";
    // The cover hangs 4rem past each side of the column from 60rem (or column + 12rem), so it
    // asks for the column + 8rem there (736px at the default 608px column and 16px text).
    let theme_cover = format!("(min-width: 60rem) calc(608px + 8rem), {theme_sizes}");
    let wide_cover = format!("(min-width: calc(900px + 12rem)) calc(900px + 8rem), {wide}");
    for (value, sizes, cover_sizes) in [
        (Some(900), wide, wide_cover.as_str()),
        (Some(608), theme_sizes, theme_cover.as_str()),
        (None, theme_sizes, theme_cover.as_str()),
    ] {
        let theme = match value {
            Some(px) => load_width(serde_json::json!(px)),
            None => load(&theme_files(), &BTreeMap::new()),
        };
        let html = theme
            .render(
                &site(),
                &page("en"),
                &Body::Post {
                    post: &p,
                    prev: None,
                    next: None,
                    comments: None,
                },
            )
            .unwrap();
        // Not a bare `sizes="..."` count: the cover preload's `imagesizes` would match it.
        let want = format!("sizes=\"{sizes}\"");
        let body = html
            .split("<source")
            .skip(1)
            .find(|s| s.contains("srcset=\"/media/3/"))
            .unwrap_or_else(|| panic!("{value:?}: no body image source"));
        assert!(
            body.split('>').next().unwrap().contains(&want),
            "{value:?}: body image: {body}"
        );
        let cover = html
            .split("<source")
            .skip(1)
            .find(|s| s.contains("srcset=\"/media/9/"))
            .unwrap_or_else(|| panic!("{value:?}: no cover source"));
        assert!(
            cover
                .split('>')
                .next()
                .unwrap()
                .contains(&format!("sizes=\"{cover_sizes}\"")),
            "{value:?}: cover: {cover}"
        );
        assert!(
            html.contains(&format!("imagesizes=\"{cover_sizes}\"")),
            "{value:?}: cover preload"
        );
    }
}

#[test]
fn inlined_css_fits_the_budget() {
    let files = theme_files();
    // Budgets: reader page CSS <= 15 KB is measured compressed, as it travels.
    // The raw cap (base plus budgets/ files, see css_cap) keeps growth visible in review.
    let cap = css_cap::css_raw_cap();
    for options in css_cap::CONFIGURATIONS {
        let chosen = options
            .iter()
            .map(|&(k, v)| (k.to_owned(), serde_json::from_str(v).unwrap()));
        let theme = load(&files, &chosen.collect());
        let len = theme.css().len();
        // Noted for the growth-against-main table (scripts/budget --growth); the largest configuration counts.
        let _ = std::process::Command::new(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/budget"),
        )
        .args(["--record", "theme-css", &len.to_string()])
        .status();
        println!("spring inlined css {options:?}: {len} bytes");
        assert!(!theme.css().contains("/*"), "comments are stripped");
        assert!(
            len < cap,
            "{options:?}: inlined css grew to {len} bytes (cap {cap}); if intended, add the line \
             'theme-css {}' to this PR's budgets/<date>-<slug>.txt (growth + 3; scripts/budget --over)",
            len + 4 - cap
        );
    }
}

#[test]
fn partial_theme_falls_back_and_bad_slots_fail() {
    let files = theme_files();
    let default = runtime(files.iter().map(|(a, b)| (a, b)));
    let manifest = default.read("theme.toml.json").unwrap();
    let style = default.read("style.css").unwrap();
    // A theme that overrides only the 404 page and one locale key.
    let child = [
        ("theme.toml.json", manifest),
        ("style.css", style),
        ("styles/writer.css", ""),
        ("styles/book.css", ""),
        ("styles/magazine.css", ""),
        ("styles/width.css", ":root{--measure:{value}px}"),
        ("styles/logo.css", ".site-logo{height:{value}px}"),
        ("styles/grid.css", ""),
        ("styles/cloud.css", ""),
        ("styles/frame.css", ""),
        ("styles/date-full.css", ""),
        ("styles/date-short.css", ""),
        (
            "templates/404.html",
            "{% extends \"base.html\" %}{% block main %}<p>{{ t(\"notfound.title\") }}</p>{% endblock %}",
        ),
        (
            "locales/en.toml.json",
            "{\"notfound\":{\"title\":\"Lost\"}}",
        ),
    ];
    let theme = Theme::load(&&child[..], Some(&default), Vec::new(), "/a").unwrap();
    let html = theme
        .render(&site(), &page("en"), &Body::NotFound { recent: &[] })
        .unwrap();
    assert!(html.contains("<p>Lost</p>"), "own template and key win");
    assert!(
        html.contains("Skip to content"),
        "base.html and its keys come from the default"
    );

    let broken = [
        ("theme.toml.json", manifest),
        ("style.css", style),
        ("styles/writer.css", ""),
        ("styles/book.css", ""),
        ("styles/magazine.css", ""),
        ("styles/width.css", ":root{--measure:{value}px}"),
        ("styles/logo.css", ".site-logo{height:{value}px}"),
        ("styles/grid.css", ""),
        ("styles/cloud.css", ""),
        ("styles/frame.css", ""),
        ("styles/date-full.css", ""),
        ("styles/date-short.css", ""),
        ("templates/404.html", "{{ slot(\"sidebar\") }}"),
    ];
    let theme = Theme::load(&&broken[..], Some(&default), Vec::new(), "/a").unwrap();
    let err = theme
        .render(&site(), &page("en"), &Body::NotFound { recent: &[] })
        .unwrap_err();
    assert!(err.detail.contains("slot.not_known"), "{}", err.detail);
    assert!(
        err.detail.contains("404.html"),
        "error names the template: {}",
        err.detail
    );
}

#[test]
fn highlighter_loads_only_on_posts_with_code() {
    let files = theme_files();
    let theme = load(&files, &BTreeMap::new());
    let mut p = post("x", "X", 0, false);
    let render = |p: &Post| {
        theme
            .render(
                &site(),
                &page("en"),
                &Body::Post {
                    post: p,
                    prev: None,
                    next: None,
                    comments: None,
                },
            )
            .unwrap()
    };
    assert!(!render(&p).contains("highlight.js"));
    // The scroll boxes (code, tables, display math) load only where one can be, so spring.js
    // stays under the theme check's 5 KB script limit.
    let scroll = "<script src=\"/theme/assets/scroll.js\" defer></script>";
    assert!(!render(&p).contains("scroll.js"));
    p.body.has_math = true;
    assert!(render(&p).contains(scroll));
    p.body.has_math = false;
    p.body.html = "<div class=\"table\"><table></table></div>".into();
    assert!(render(&p).contains(scroll));
    p.body.html = String::new();
    p.body.has_code = true;
    assert!(render(&p).contains("<script src=\"/theme/assets/highlight.js\" defer></script>"));
    assert!(render(&p).contains(scroll));
}

#[test]
fn callout_labels_are_css_strings_on_posts_with_alerts_only() {
    // A label with every character HTML escaping would get wrong inside <style>.
    let files: Vec<(String, String)> = theme_files()
        .into_iter()
        .map(|(k, v)| {
            let v = if k == "locales/en.toml" {
                v.replacen(
                    "note = \"Note\"",
                    r#"note = "Q&A \"x\" </style> \\ Don't""#,
                    1,
                )
            } else {
                v
            };
            (k, v)
        })
        .collect();
    let theme = load(&files, &BTreeMap::new());
    let mut p = post("x", "X", 0, false);
    let render = |p: &Post| {
        theme
            .render(
                &site(),
                &page("en"),
                &Body::Post {
                    post: p,
                    prev: None,
                    next: None,
                    comments: None,
                },
            )
            .unwrap()
    };
    assert!(!render(&p).contains("--l-callout-note:"));
    p.body.html = "<div class=\"callout\" data-kind=\"note\" role=\"note\"><p>x</p></div>".into();
    let html = render(&p);
    assert!(
        html.contains(r#"--l-callout-note:"Q\26 A \"x\" \3c /style\3e  \\ Don't";"#),
        "{}",
        &html[html.find("--l-callout-note:").unwrap()..][..80]
    );
    assert!(html.contains(r#"--l-callout-tip:"Tip";"#));
    assert_eq!(
        html.matches("</style>").count(),
        2,
        "the label never closes the element"
    );
}

#[test]
fn post_flags_reach_templates() {
    let files = theme_files();
    let default = runtime(files.iter().map(|(a, b)| (a, b)));
    let child = [
        ("theme.toml.json", default.read("theme.toml.json").unwrap()),
        ("style.css", ""),
        ("styles/writer.css", ""),
        ("styles/book.css", ""),
        ("styles/magazine.css", ""),
        ("styles/width.css", ":root{--measure:{value}px}"),
        ("styles/logo.css", ".site-logo{height:{value}px}"),
        ("styles/grid.css", ""),
        ("styles/cloud.css", ""),
        ("styles/frame.css", ""),
        ("styles/date-full.css", ""),
        ("styles/date-short.css", ""),
        (
            "templates/post.html",
            "{{ post.has_code }} {{ post.has_math }} {{ post.has_embed }} {{ post.reading_minutes }}",
        ),
    ];
    let theme = Theme::load(&&child[..], Some(&default), Vec::new(), "/a").unwrap();
    let mut p = post("x", "X", 0, false);
    p.body.has_code = true;
    p.body.reading_minutes = 7;
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: &p,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert_eq!(html, "True False False 7");
}

/// A theme following the documented plural format shows the right form per language, and
/// a key found nowhere is reported for the Worker to log.
#[test]
fn plural_messages_and_missing_keys_in_theme_locales() {
    let mut files = theme_files();
    for (path, text) in &mut files {
        match path.as_str() {
            "locales/en.toml" => text.push_str(
                "\n[test]\nposts = { one = \"{count} post\", other = \"{count} posts\" }\n",
            ),
            "templates/home.html" => {
                // Inside the last block: text outside blocks of a child template is ignored.
                let at = text.rfind("{% endblock %}").unwrap();
                text.insert_str(at, "<p id=\"plural\">{{ t(\"test.posts\", count=1) }}|{{ t(\"test.posts\", count=3) }}|{{ t(\"test.posts\", count=5) }}|{{ t(\"test.posts\", count=21) }}|{{ t(\"test.gone\") }}</p>");
            }
            _ => {}
        }
    }
    files.push((
        "locales/ru.toml".into(),
        "[test]\nposts = { one = \"{count} \u{437}\u{430}\u{43f}\u{438}\u{441}\u{44c}\", few = \"{count} \u{437}\u{430}\u{43f}\u{438}\u{441}\u{438}\", many = \"{count} \u{437}\u{430}\u{43f}\u{438}\u{441}\u{435}\u{439}\", other = \"{count} \u{437}\u{430}\u{43f}\u{438}\u{441}\u{438}\" }\n".into(),
    ));
    let theme = load(&files, &BTreeMap::new());
    let render = |lang: &str| {
        theme
            .render_reporting(
                &site(),
                &page(lang),
                &Body::Home {
                    posts: &[],
                    older_url: None,
                    newer_url: None,
                    paging: None,
                },
            )
            .unwrap()
    };
    let line = |r: &plumblog_render::Report| {
        let html = &r.html;
        let start = html.find("<p id=\"plural\">").unwrap() + 15;
        html[start..start + html[start..].find("</p>").unwrap()].to_owned()
    };
    let en = render("en");
    assert_eq!(line(&en), "1 post|3 posts|5 posts|21 posts|test.gone");
    // Missing keys come back with the page, once each, and do not leak into the next render.
    assert_eq!(en.missing, [("en".to_owned(), "test.gone".to_owned())]);
    let ru = render("ru");
    assert_eq!(
        line(&ru),
        "1 \u{437}\u{430}\u{43f}\u{438}\u{441}\u{44c}|3 \u{437}\u{430}\u{43f}\u{438}\u{441}\u{438}|5 \u{437}\u{430}\u{43f}\u{438}\u{441}\u{435}\u{439}|21 \u{437}\u{430}\u{43f}\u{438}\u{441}\u{44c}|test.gone"
    );
    assert_eq!(ru.missing, [("ru".to_owned(), "test.gone".to_owned())]);
}

#[test]
fn post_seo_uses_cover_translations_and_absolute_urls() {
    let files = theme_files();
    let theme = load(&files, &BTreeMap::new());
    let mut p = post("hello", "Hello", 1_790_942_400, false);
    p.cover = Some(Image {
        src: "/media/cover.avif".into(),
        srcset: None,
        width: 1200,
        height: 630,
        alt: String::new(),
        sources: vec![],
    });
    p.translations = vec![Alternate {
        lang: "vi".into(),
        url: "/vi/xin-chao".into(),
    }];
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: &p,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert!(html.contains("<meta property=\"og:type\" content=\"article\">"));
    assert!(
        html.contains(
            "<meta property=\"og:image\" content=\"https://example.com/media/cover.avif\">"
        )
    );
    assert!(html.contains("<meta name=\"twitter:card\" content=\"summary_large_image\">"));
    assert!(html.contains("<meta property=\"og:image:width\" content=\"1200\">"));
    assert!(html.contains("<meta property=\"og:image:height\" content=\"630\">"));
    assert!(html.contains(
        "<meta name=\"twitter:image\" content=\"https://example.com/media/cover.avif\">"
    ));
    // No description, no alt tags.
    assert!(!html.contains("og:image:alt") && !html.contains("twitter:image:alt"));
    assert!(
        html.contains(
            "<meta property=\"article:published_time\" content=\"2026-10-02T12:00:00Z\">"
        )
    );
    // hreflang lists every version, this one included.
    assert!(
        html.contains(
            "<link rel=\"alternate\" hreflang=\"en\" href=\"https://example.com/hello\">"
        )
    );
    assert!(html.contains(
        "<link rel=\"alternate\" hreflang=\"vi\" href=\"https://example.com/vi/xin-chao\">"
    ));
    // The default language's version is also the fallback for every other language.
    assert!(html.contains(
        "<link rel=\"alternate\" hreflang=\"x-default\" href=\"https://example.com/hello\">"
    ));
    assert!(html.contains("\"image\":[\"https://example.com/media/cover.avif\"]"));
    assert!(html.contains("\"@type\":\"BlogPosting\""));
    assert!(html.contains("<meta property=\"og:locale\" content=\"en_US\">"));
    let br = theme
        .render(
            &site(),
            &page("pt-br"),
            &Body::Home {
                posts: &[],
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(br.contains("<meta property=\"og:locale\" content=\"pt_BR\">"));
    // No known territory: no tag rather than a wrong one.
    let unknown = theme
        .render(
            &site(),
            &page("tlh"),
            &Body::Home {
                posts: &[],
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(!unknown.contains("og:locale"));
}

#[test]
fn json_ld_cannot_close_its_script_element() {
    let files = theme_files();
    let theme = load(&files, &BTreeMap::new());
    let p = post("x", "</script><script>alert(1)</script>", 0, false);
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: &p,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    let ld = html
        .split("<script type=\"application/ld+json\">")
        .nth(1)
        .unwrap();
    let ld = &ld[..ld.find("</script>").unwrap()];
    assert!(
        !ld.contains('<'),
        "JSON-LD escapes < so the title cannot end the script: {ld}"
    );
    assert!(ld.contains("\\u003c/script\\u003e"));
}

/// The comment section: absent when off; approved items with escaped names, a no-JS note,
/// the notice whitelist for theme JS (never a notice in the HTML itself), and the note when
/// older comments are left out.
#[test]
fn comments_section() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let p = post("x", "X", 0, false);
    let show = |c: Option<&Comments>| {
        theme
            .render(
                &site(),
                &page("en"),
                &Body::Post {
                    post: &p,
                    prev: None,
                    next: None,
                    comments: c,
                },
            )
            .unwrap()
    };
    assert!(!show(None).contains("id=\"comments\""));
    let mut c = Comments {
        open: true,
        items: vec![CommentItem {
            id: 7,
            author: "<b>Ann</b>".into(),
            owner: false,
            created_at: 1_772_668_800,
            html: "<p>hi</p>\n".into(),
            edited: false,
            reply_to: String::new(),
            replies: Vec::new(),
        }],
        count: 1,
        action_url: "/x/comments".into(),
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
    let html = show(Some(&c));
    assert!(html.contains("<li class=\"comment\" id=\"c7\">"), "{html}");
    assert!(html.contains("&lt;b&gt;Ann&lt;/b&gt;"));
    assert!(html.contains("<time datetime=\"2026-03-05\">"));
    assert!(html.contains("<p>hi</p>"));
    assert!(html.contains("action=\"/x/comments\" method=\"post\""));
    assert!(html.contains("class=\"hint nojs\""));
    // No result line in the cached page: the live region is empty and hidden until the script fills it.
    assert!(!html.contains("class=\"notice is-"));
    assert!(html.contains("<div class=\"comment-live\" id=\"comment_live\" role=\"status\" aria-live=\"polite\"></div>"));
    assert!(html.contains("<template id=\"comment_notices\">"));
    assert!(html.contains("<p data-code=\"pending\">Thanks."));
    assert!(html.contains(
        "<p data-code=\"comments.too_many_links\">Too many links: a comment may hold at most 30.</p>"
    ));
    assert!(html.contains("Enter a name of 1 to 60 characters."));
    assert!(html.contains("Write a comment of 1 to 5000 characters."));
    assert!(html.contains("maxlength=\"60\" autocomplete=\"name\""));
    assert!(html.contains("<p data-code=\"error\">Your comment was not sent."));
    assert!(!html.contains("class=\"comments-pages\""));
    // Older comments are a plain link to the next page; a later page also links back, and the
    // links are the page's own, so the cached page needs no script for them.
    c.more = true;
    c.older_url = "/x/comments/2".into();
    let first = show(Some(&c));
    assert!(
        first.contains("<a rel=\"next\" href=\"/x/comments/2\">Older comments</a>"),
        "{first}"
    );
    assert!(!first.contains("Newer comments"));
    c.page = 2;
    c.newer_url = "/x".into();
    let second = show(Some(&c));
    assert!(
        second.contains("<a rel=\"prev\" href=\"/x\">Newer comments</a>"),
        "{second}"
    );
    assert!(second.contains("Older comments"));
    c.more = false;
    c.older_url.clear();
    let last = show(Some(&c));
    assert!(
        last.contains("Newer comments") && !last.contains("Older comments"),
        "{last}"
    );
    c.more = true;
    c.older_url = "/x/comments/2".into();
    c.page = 1;
    c.newer_url.clear();
    c.open = false;
    let closed = show(Some(&c));
    assert!(!closed.contains("<form class=\"comment-form\""));
    assert!(closed.contains("Comments are closed."));
    // Closed with nothing to show: one line, not "No comments yet." over "Comments are closed."
    // (the section stays: a form sent from an older cached page lands on #comments to say why).
    c.items.clear();
    c.more = false;
    let empty = show(Some(&c));
    assert!(empty.contains("Comments are closed."), "{empty}");
    assert!(!empty.contains("No comments yet."), "{empty}");
    c.open = true;
    assert!(show(Some(&c)).contains("No comments yet."));
}

/// Threads: replies nest one level under their root, the Author badge and the edited mark show,
/// a reply to a reply names who it answers, and every comment has a reply link while the form
/// has the hidden target and the plain forget form. A closed section has none of these links.
#[test]
fn comment_threads() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let p = post("x", "X", 0, false);
    let show = |c: &Comments| {
        theme
            .render(
                &site(),
                &page("en"),
                &Body::Post {
                    post: &p,
                    prev: None,
                    next: None,
                    comments: Some(c),
                },
            )
            .unwrap()
    };
    let item = |id, author: &str| CommentItem {
        id,
        author: author.into(),
        owner: false,
        created_at: 1_772_668_800,
        html: format!("<p>text {id}</p>"),
        edited: false,
        reply_to: String::new(),
        replies: Vec::new(),
    };
    let mut root = item(1, "Ann");
    let mut by_author = item(2, "Plum");
    by_author.owner = true;
    by_author.edited = true;
    let mut to_reply = item(3, "Bob");
    to_reply.reply_to = "Plum".into();
    root.replies = vec![by_author, to_reply];
    let mut c = Comments {
        open: true,
        items: vec![root],
        count: 3,
        action_url: "/x/comments".into(),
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
    let html = show(&c);
    // Order: the root, then its replies inside it, oldest first.
    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {html}"))
    };
    assert!(at("id=\"c1\"") < at("<ol class=\"comment-list replies\">"));
    assert!(at("<ol class=\"comment-list replies\">") < at("id=\"c2\""));
    assert!(at("id=\"c2\"") < at("id=\"c3\""));
    assert!(html.contains("<li class=\"comment is-owner is-reply\" id=\"c2\">"));
    assert!(html.contains("<span class=\"badge\">Author</span>"));
    assert_eq!(html.matches("class=\"edited\"").count(), 1);
    assert_eq!(
        html.matches("<p class=\"reply-to\" dir=\"auto\">@Plum</p>")
            .count(),
        1
    );
    // The count is every comment shown, replies included.
    assert!(html.contains("<span class=\"count\">3</span>"), "{html}");
    // One reply link each, carrying the target and the name; the form carries the hidden target.
    assert_eq!(
        html.matches("class=\"reply\" href=\"#comment_form\"")
            .count(),
        3
    );
    assert!(html.contains("data-reply=\"3\" data-author=\"Bob\""));
    assert!(html.contains("<input type=\"hidden\" name=\"reply_to\" value=\"\">"));
    assert!(html.contains("<p class=\"replying\" hidden>"));
    assert!(html.contains("data-label=\"Replying to @@\""));
    // Forget: a plain POST with no script, the same URL, action=forget.
    assert!(html.contains("<form class=\"forget\" action=\"/x/comments\" method=\"post\">"));
    assert!(html.contains("<input type=\"hidden\" name=\"action\" value=\"forget\">"));
    // The result words every action redirects with have a line.
    for word in [
        "pending",
        "posted",
        "edited",
        "deleted",
        "forgotten",
        "auth.forbidden",
    ] {
        assert!(
            html.contains(&format!("<p data-code=\"{word}\">")),
            "{word}"
        );
    }
    // Closed: the thread stays readable, with no reply links, no form, no forget and no script.
    c.open = false;
    let closed = show(&c);
    assert!(
        !closed.contains("\"use strict\";"),
        "a closed post carries no script"
    );
    assert!(closed.contains("id=\"c3\""));
    assert!(!closed.contains("class=\"reply\""));
    assert!(!closed.contains("class=\"forget\""));
}

/// Avatars: a round initial with a tone from the name (the same for one name, either case); a
/// name with no letter or digit gets none; markup in a name is escaped, never run.
#[test]
fn comment_avatars() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let p = post("x", "X", 0, false);
    let item = |id, author: &str| CommentItem {
        id,
        author: author.into(),
        owner: false,
        created_at: 1_772_668_800,
        html: format!("<p>text {id}</p>"),
        edited: false,
        reply_to: String::new(),
        replies: Vec::new(),
    };
    let c = Comments {
        open: false,
        items: vec![
            item(1, "Ann"),
            item(2, "ann"),
            item(3, "\u{1f389}\u{1f389}"),
            item(4, "<b>x</b>"),
        ],
        count: 4,
        action_url: "/x/comments".into(),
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
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: &p,
                prev: None,
                next: None,
                comments: Some(&c),
            },
        )
        .unwrap();
    let li = |id: i64| {
        let from = html.find(&format!("id=\"c{id}\"")).unwrap();
        let rest = &html[from..];
        rest[..rest.find("</li>").unwrap()].to_owned()
    };
    let tone = |li: &str| {
        let at = li.find("data-tone=\"").map(|i| i + 11);
        at.map(|i| li[i..=i].to_owned())
    };
    let (ann, lower) = (li(1), li(2));
    assert!(ann.contains("aria-hidden=\"true\">A</span>"), "{ann}");
    assert!(tone(&ann).is_some());
    assert_eq!(tone(&ann), tone(&lower), "one name, one tone");
    assert!(
        !li(3).contains("class=\"avatar\""),
        "an emoji-only name has no avatar"
    );
    let markup = li(4);
    assert!(
        markup.contains("&lt;b&gt;x&lt;&#x2F;b&gt;") || markup.contains("&lt;b&gt;x&lt;/b&gt;"),
        "{markup}"
    );
    assert!(!markup.contains("<b>x</b>"), "{markup}");
}

/// The comments script (C3b): inlined once, only with the form, with every hook it reads in the
/// partial (tools/theme-test/comments.test.mjs mirrors this markup); a closed post carries none.
#[test]
fn comment_script_hooks() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let p = post("x", "X", 0, false);
    let mut c = Comments {
        open: true,
        items: Vec::new(),
        count: 0,
        action_url: "/x/comments".into(),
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
    let show = |c: &Comments| {
        let body = Body::Post {
            post: &p,
            prev: None,
            next: None,
            comments: Some(c),
        };
        theme.render(&site(), &page("en"), &body).unwrap()
    };
    let html = show(&c);
    let at = html.find("\"use strict\";").expect("the script is inlined");
    assert_eq!(
        html.matches("\"use strict\";").count(),
        1,
        "one inline script"
    );
    let end = html[at..].find("</script>").expect("it closes");
    assert!(
        !html[at..at + end].contains("</"),
        "no tag can end it early"
    );
    let hooks = [
        "<div class=\"comment-compose\" id=\"comment_compose\">",
        "<template id=\"comment_labels\">",
        "<template id=\"comment_notices\">",
        "<div class=\"comment-live\" id=\"comment_live\" role=\"status\" aria-live=\"polite\">",
        "<div class=\"comment-draft\" hidden aria-live=\"polite\">",
        "data-act=\"preview\" hidden>",
    ];
    for hook in hooks {
        assert!(html.contains(hook), "{hook}");
    }
    let labels = [
        "waiting",
        "edited",
        "edit",
        "delete",
        "delete_confirm",
        "save",
        "cancel",
        "preview",
        "preview_hide",
        "preview_empty",
        "body",
    ];
    for code in labels {
        assert!(
            html.contains(&format!("<p data-code=\"{code}\">")),
            "label {code}"
        );
    }
    c.open = false;
    assert!(
        !show(&c).contains("\"use strict\";"),
        "a closed post carries no script"
    );
}

#[test]
fn empty_site_description_falls_back_in_meta() {
    let files = theme_files();
    let theme = load(&files, &BTreeMap::new());
    let a = post("first", "First", 1_772_668_800, false);
    let posts = [&a];
    let mut bare = site();
    bare.description = String::new();
    let home = |lang: &str| {
        theme
            .render(
                &bare,
                &page(lang),
                &Body::Home {
                    posts: &posts,
                    older_url: None,
                    newer_url: None,
                    paging: None,
                },
            )
            .unwrap()
    };
    // Lighthouse SEO fails an empty description; never print one.
    let en = home("en");
    assert!(!en.contains("content=\"\""), "no empty meta content");
    assert!(en.contains("<meta name=\"description\" content=\"Posts from Plum Notes\">"));
    assert!(en.contains("<meta property=\"og:description\" content=\"Posts from Plum Notes\">"));
    assert!(home("vi").contains(
        "<meta name=\"description\" content=\"B\u{e0}i vi\u{1ebf}t t\u{1eeb} Plum Notes\">"
    ));
    // A set description wins.
    let set = theme
        .render(
            &site(),
            &page("en"),
            &Body::Home {
                posts: &posts,
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(set.contains("<meta name=\"description\" content=\"A test blog.\">"));
}

#[test]
fn a_cover_alt_is_printed_and_an_unset_origin_prints_no_image() {
    let files = theme_files();
    let theme = load(&files, &BTreeMap::new());
    let mut p = post("hello", "Hello", 1_790_942_400, false);
    p.cover = Some(Image {
        src: "/media/cover.webp".into(),
        srcset: None,
        width: 960,
        height: 480,
        alt: "A \"view\"".into(),
        sources: vec![],
    });
    let render = |origin: &str| {
        let mut info = page("en");
        info.origin = origin.into();
        theme
            .render(
                &site(),
                &info,
                &Body::Post {
                    post: &p,
                    prev: None,
                    next: None,
                    comments: None,
                },
            )
            .unwrap()
    };
    let html = render("https://example.com");
    assert!(html.contains("<meta property=\"og:image:alt\" content=\"A &quot;view&quot;\">"));
    assert!(html.contains("<meta name=\"twitter:image:alt\" content=\"A &quot;view&quot;\">"));
    let none = render(plumblog_render::UNSET_ORIGIN);
    assert!(!none.contains("og:image") && !none.contains("twitter:image"));
    assert!(!none.contains("\"image\":["));
    assert!(none.contains("<meta name=\"twitter:card\" content=\"summary\">"));
}

fn render_post(p: &Post) -> String {
    load(&theme_files(), &BTreeMap::new())
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: p,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap()
}

#[test]
fn post_body_images_are_sized_and_responsive_with_the_themes_sizes() {
    let mut p = post("pics", "Pics", 1_790_942_400, false);
    p.body.html = "<figure><img src=\"/media/3/cat.jpg\" alt=\"Cat\" loading=\"lazy\" decoding=\"async\">\
<figcaption>Nap</figcaption></figure>\n<p><img src=\"/media/4/dog.png\" alt=\"Dog\" loading=\"lazy\" decoding=\"async\"></p>"
        .into();
    let v = |name: &str, mime: &str, width| ImageVariant {
        name: name.into(),
        mime: mime.into(),
        width,
    };
    p.media.insert(
        3,
        PostImage {
            name: "cat.jpg".into(),
            width: 1200,
            height: 800,
            variants: vec![
                v("480-a.avif", "image/avif", 480),
                v("480-a.webp", "image/webp", 480),
            ],
            video: false,
        },
    );
    p.media.insert(
        4,
        PostImage {
            name: "dog.png".into(),
            width: 640,
            height: 480,
            variants: vec![],
            video: false,
        },
    );
    let html = render_post(&p);
    let sizes = "(min-width: 42rem) 38rem, calc(100vw - 2rem)";
    assert!(html.contains(&format!(
        "<source type=\"image/avif\" srcset=\"/media/3/480-a.avif 480w\" sizes=\"{sizes}\">"
    )));
    assert!(html.contains("<source type=\"image/webp\" srcset=\"/media/3/480-a.webp 480w\""));
    assert!(html.contains(
        "<img src=\"/media/3/cat.jpg\" alt=\"Cat\" width=\"1200\" height=\"800\" decoding=\"async\"></picture><figcaption>Nap</figcaption>"
    ));
    // Not in a `picture`, and lazy because it is not the first.
    assert!(html.contains(
        "<p><img src=\"/media/4/dog.png\" alt=\"Dog\" width=\"640\" height=\"480\" loading=\"lazy\" decoding=\"async\"></p>"
    ));
}

#[test]
fn cover_with_sources_is_a_sized_picture_and_preloads_the_best_format() {
    let mut p = post("cover", "Cover", 1_790_942_400, false);
    p.cover = Some(Image {
        src: "/media/9/cover.jpg".into(),
        srcset: None,
        width: 1600,
        height: 900,
        alt: "Cover".into(),
        sources: vec![ImageSource {
            mime: "image/avif".into(),
            srcset: "/media/9/480-a.avif 480w, /media/9/960-a.avif 960w".into(),
        }],
    });
    let html = render_post(&p);
    let set = "/media/9/480-a.avif 480w, /media/9/960-a.avif 960w";
    assert!(html.contains(&format!(
        "<link rel=\"preload\" as=\"image\" type=\"image/avif\" imagesrcset=\"{set}\""
    )));
    assert!(html.contains(&format!(
        "<picture><source type=\"image/avif\" srcset=\"{set}\""
    )));
    assert!(html.contains("width=\"1600\" height=\"900\" alt=\"Cover\""));
    assert!(html.contains("</picture>"));
    // The cover is the LCP image: its request goes out before the font preloads, which would
    // otherwise take the first bytes of a slow connection (#159).
    let image = html.find("<link rel=\"preload\" as=\"image\"").unwrap();
    let font = html.find("as=\"font\"").expect("the theme preloads fonts");
    assert!(image < font, "cover preload after the font preloads");
}

fn item(name: &str, url: &str, description: &str, count: usize) -> plumblog_render::IndexItem {
    plumblog_render::IndexItem {
        name: name.into(),
        url: url.into(),
        description: description.into(),
        count,
    }
}

#[test]
fn index_pages_render_names_counts_and_plurals() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let long = "An extremely long tag name that must wrap instead of pushing the page sideways";
    let items = [
        item("\u{110}\u{E0} L\u{1EA1}t", "/tag/da-lat", "", 1),
        item(long, "/tag/long", "", 12),
    ];
    let render = |lang: &str, body: &Body<'_>| theme.render(&site(), &page(lang), body).unwrap();
    let tags = render("en", &Body::TagIndex { items: &items });
    assert!(tags.contains("<h1 class=\"list-title\">Tags</h1>"));
    assert!(tags.contains(
        "href=\"/tag/da-lat\" dir=\"auto\">\u{110}\u{E0} L\u{1EA1}t</a><span class=\"count\">1 post</span>"
    ));
    assert!(tags.contains(&format!("{long}</a><span class=\"count\">12 posts</span>")));
    let vi = render("vi", &Body::TagIndex { items: &items });
    assert!(vi.contains("<h1 class=\"list-title\">Th\u{1EBB}</h1>"));
    assert!(vi.contains("12 b\u{E0}i"));

    let series = [item("Series <one>", "/series/one", "About <it>", 3)];
    let html = render("en", &Body::SeriesIndex { items: &series });
    assert!(html.contains("Series &lt;one&gt;"));
    assert!(html.contains("<p class=\"index-desc\" dir=\"auto\">About &lt;it&gt;</p>"));
    let plain = [item("S", "/series/s", "", 2)];
    let no_desc = render("en", &Body::SeriesIndex { items: &plain });
    assert!(!no_desc.contains("index-desc\""), "no empty description");

    let years = [plumblog_render::YearItem {
        year: 2026,
        url: "/archive/2026".into(),
        count: 2,
    }];
    let html = render("en", &Body::ArchiveIndex { years: &years });
    assert!(html.contains("<h1 class=\"list-title\">Archive</h1>"));
    assert!(
        html.contains("<a href=\"/archive/2026\">2026</a><span class=\"count\">2 posts</span>")
    );
}

fn nav_item(label: &str, url: &str, kind: &'static str) -> plumblog_render::NavItem {
    plumblog_render::NavItem {
        label: label.into(),
        url: url.into(),
        current: false,
        kind,
        rel: "",
    }
}

/// The footer menu is the list the Worker gives (`site.footer_nav`), in its order; an empty one
/// prints no landmark at all, never an empty list.
#[test]
fn the_footer_menu_prints_its_items_and_nothing_when_empty() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = post("a", "A", 0, false);
    let render = |site: &Site| {
        theme
            .render(
                site,
                &page("en"),
                &Body::Home {
                    posts: &[&a],
                    older_url: None,
                    newer_url: None,
                    paging: None,
                },
            )
            .unwrap()
    };
    let none = render(&site());
    assert!(!foot(&none).contains("<nav"), "{}", foot(&none));
    assert!(none.contains("<p class=\"foot-note\">Footer</p>"));
    let mut some = site();
    let mut gh = nav_item("GitHub", "https://github.com/x", "link");
    gh.rel = "noopener";
    let mut here = nav_item("About", "/about", "page");
    here.current = true;
    some.footer_nav = vec![nav_item("Tags", "/tag", "index"), here, gh];
    let f = render(&some);
    let f = foot(&f);
    assert!(
        f.contains("<nav class=\"foot-links\" aria-label=\"Footer\">"),
        "{f}"
    );
    let tags = f.find("<a href=\"/tag\">Tags</a>").unwrap();
    let about = f
        .find("<a href=\"/about\" aria-current=\"page\">About</a>")
        .unwrap();
    let github = f
        .find("<a href=\"https://github.com/x\" rel=\"noopener\">GitHub</a>")
        .unwrap();
    assert!(tags < about && about < github, "{f}");
}

/// The header's site menu and the footer's are two landmarks with distinct names.
#[test]
fn the_header_and_footer_menus_have_distinct_names() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = post("a", "A", 0, false);
    let mut s = site();
    s.nav = vec![nav_item("About", "/about", "page")];
    s.footer_nav = vec![nav_item("RSS", "/feed.xml", "index")];
    let html = theme
        .render(
            &s,
            &page("en"),
            &Body::Home {
                posts: &[&a],
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(html.contains("<nav class=\"site-nav\" aria-label=\"Main\">"));
    assert!(html.contains("<nav class=\"foot-links\" aria-label=\"Footer\">"));
}

#[test]
fn related_posts_show_after_the_article_and_only_when_there_are_some() {
    let mut p = post("a", "A", 0, false);
    assert!(!render_post(&p).contains("class=\"related\""));
    let long = "A very long related post title that goes on and on and on and on and on and on";
    p.related = vec![
        plumblog_render::RelatedPost {
            title: "B <b>".into(),
            url: "/b".into(),
            lang: "en".into(),
            published_at: 1_772_668_800,
        },
        plumblog_render::RelatedPost {
            title: long.into(),
            url: "/c".into(),
            lang: "en".into(),
            published_at: 1_740_000_000,
        },
    ];
    let html = render_post(&p);
    assert!(html.contains("<h2 id=\"related_title\">Related posts</h2>"));
    assert!(html.contains(
        "<li><a href=\"/b\">B &lt;b&gt;</a><time datetime=\"2026-03-05\">Mar 5, 2026</time></li>"
    ));
    assert!(html.contains(&format!("<a href=\"/c\">{long}</a>")));
    let art = html.find("</article>").unwrap();
    let rel = html.find("class=\"related\"").unwrap();
    assert!(art < rel, "after the article");
}

/// #461: a title in another language than the page carries its lang (CJK rules, screen
/// readers' voice) in the pager and related posts; the label stays in the page's language.
#[test]
fn pager_and_related_titles_in_another_language_say_so() {
    let mut a = post("a", "A", 0, false);
    let mut ja = post("ja-post", "\u{65e5}\u{672c}", 0, false);
    ja.lang = "ja".into();
    let en = post("b", "B", 0, false);
    let related = |lang: &str, url: &str| plumblog_render::RelatedPost {
        title: "R".into(),
        url: url.into(),
        lang: lang.into(),
        published_at: 0,
    };
    a.related = vec![related("ja", "/ja/r"), related("en", "/r")];
    let html = load(&theme_files(), &BTreeMap::new())
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: &a,
                prev: Some(&ja),
                next: Some(&en),
                comments: None,
            },
        )
        .unwrap();
    assert!(
        html.contains(
            "<a class=\"prev\" href=\"/ja-post\" rel=\"prev\" lang=\"ja\"><span lang=\"en\">Previous</span>"
        ),
        "{html}"
    );
    assert!(
        html.contains("<a class=\"next\" href=\"/b\" rel=\"next\"><span>Next</span>B</a>"),
        "same language: no lang"
    );
    assert!(html.contains("<a href=\"/ja/r\" lang=\"ja\">R</a>"));
    assert!(html.contains("<a href=\"/r\">R</a>"));
}

#[test]
fn an_empty_footer_text_prints_no_note_and_no_separator() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = post("a", "A", 0, false);
    let mut bare = site();
    bare.footer = String::new();
    bare.footer_nav = vec![
        nav_item("Tags", "/tag", "index"),
        nav_item("RSS", "/feed.xml", "index"),
    ];
    let html = theme
        .render(
            &bare,
            &page("en"),
            &Body::Home {
                posts: &[&a],
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    let foot = html
        .split("<footer")
        .nth(1)
        .unwrap()
        .split("</footer>")
        .next()
        .unwrap();
    assert!(!foot.contains("foot-note"), "{foot}");
    assert!(
        !foot.contains("&middot;") && !foot.contains('\u{B7}'),
        "{foot}"
    );
    // The credit, then the menu's items in one group.
    let tags = foot.find("href=\"/tag\"").unwrap();
    let feed = foot.find("href=\"/feed.xml\"").unwrap();
    let nav = foot.find("<nav class=\"foot-links\"").unwrap();
    assert!(foot.find("foot-credit").unwrap() < nav && nav < tags && tags < feed);
}

#[test]
fn author_page_and_byline() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let name = "\u{110}\u{1ED7} Th\u{1ECB} Mai";
    let a = post("first", "First", 1_772_668_800, false);
    let author = Link {
        name: name.into(),
        url: "/author/mai".into(),
    };
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Author {
                author: &author,
                posts: &[&a],
                older_url: Some("/author/mai/page/2".into()),
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(html.contains(&format!(
        "<h1 class=\"list-title\" dir=\"auto\">{name}</h1>"
    )));
    assert!(html.contains(&format!("<title>{name} - Plum Notes</title>")));
    assert!(html.contains("href=\"/author/mai/page/2\" rel=\"next\">Older posts"));
    assert!(html.contains("class=\"posts"));

    // The byline links the author page; JSON-LD names the same person with an absolute URL.
    let mut p = post("by", "By", 1_790_942_400, false);
    p.author = Some(plumblog_render::AuthorRef {
        name: name.into(),
        url: "/author/mai".into(),
    });
    let html = render_post(&p);
    assert!(
        html.contains(&format!(
            "<span class=\"byline\">By <a href=\"/author/mai\" rel=\"author\" dir=\"auto\">{name}</a></span>"
        )),
        "{html}"
    );
    assert!(html.contains(&format!(
        "\"author\":{{\"@type\":\"Person\",\"name\":\"{name}\",\"url\":\"https://example.com/author/mai\"}}"
    )));

    // No page for the author (unlisted language): the name, no link, no url in JSON-LD.
    p.author.as_mut().unwrap().url = String::new();
    let html = render_post(&p);
    assert!(html.contains(&format!("By <span dir=\"auto\">{name}</span>")));
    assert!(html.contains(&format!(
        "\"author\":{{\"@type\":\"Person\",\"name\":\"{name}\"}}"
    )));

    // No author (a static page): no byline, and the publisher stays the author.
    p.author = None;
    let html = render_post(&p);
    assert!(!html.contains("class=\"byline\""));
    assert!(html.contains("\"author\":{\"@type\":\"Organization\""));

    // Vietnamese uses its own word.
    let mut p = post("by", "By", 1_790_942_400, false);
    p.lang = "vi".into();
    p.author = Some(plumblog_render::AuthorRef {
        name: name.into(),
        url: "/vi/author/mai".into(),
    });
    let html = theme
        .render(
            &site(),
            &page("vi"),
            &Body::Post {
                post: &p,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert!(
        html.contains("T\u{e1}c\u{a0}gi\u{1ea3}: <a href=\"/vi/author/mai\""),
        "{html}"
    );
}

fn render_home(lang: &str, posts: &[&Post]) -> String {
    let files = theme_files();
    let theme = load(&files, &BTreeMap::new());
    theme
        .render(
            &site(),
            &page(lang),
            &Body::Home {
                posts,
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap()
}

#[test]
fn a_list_item_in_another_language_is_marked_and_a_same_language_one_is_not() {
    let en = post("hello", "Hello", 1_790_942_400, false);
    let mut vi = post("xin-chao", "Xin ch\u{e0}o", 1_790_942_400, false);
    vi.lang = "vi".into();
    vi.url = "/vi/xin-chao".into();
    vi.tags = vec![Link {
        name: "rust".into(),
        url: "/vi/tag/rust".into(),
    }];

    // An English listing with a Vietnamese fallback item: it keeps its own URL and language.
    let html = render_home("en", &[&en, &vi]);
    assert!(html.contains("href=\"/vi/xin-chao\" hreflang=\"vi\""));
    assert!(html.contains("<h3 class=\"entry-title\" lang=\"vi\">Xin ch\u{e0}o</h3>"));
    assert!(html.contains("<span class=\"lang-badge\" lang=\"vi\">VI</span>"));
    assert_eq!(
        html.matches("lang-badge\"").count(),
        1,
        "only the other language"
    );
    assert!(
        html.contains("<a class=\"entry\" href=\"/hello\">"),
        "same language: no hreflang, no lang"
    );
    assert!(html.contains("<h3 class=\"entry-title\">Hello</h3>"));

    // The Vietnamese listing treats the English post as the fallback; its link is its own.
    let html = render_home("vi", &[&vi, &en]);
    assert!(html.contains("href=\"/hello\" hreflang=\"en\""));
    assert!(html.contains("<span class=\"lang-badge\" lang=\"en\">EN</span>"));
    assert_eq!(html.matches("lang-badge\"").count(), 1);
}

#[test]
fn a_language_without_a_short_label_falls_back_to_its_code() {
    let mut p = post("x", "X", 1_790_942_400, false);
    p.lang = "sv".into();
    let html = render_home("en", &[&p]);
    assert!(html.contains("<span class=\"lang-badge\" lang=\"sv\">SV</span>"));
}

/// The post's day is the site zone's: 2026-06-10 18:30 UTC is already the 11th in Ho Chi Minh
/// City. The page says the day only: no zone name, offset or time reaches a reader.
#[test]
fn the_date_shown_is_the_site_zones_and_the_zone_itself_is_never_shown() {
    let at = 1_781_116_200;
    let render_in = |zone: &str| {
        let mut p = post("a", "A", at, false);
        p.related = vec![plumblog_render::RelatedPost {
            title: "B".into(),
            url: "/b".into(),
            lang: "en".into(),
            published_at: at,
        }];
        let mut s = site();
        s.zone = plumblog_render::Zone::parse(zone).unwrap();
        load(&theme_files(), &BTreeMap::new())
            .render(
                &s,
                &page("en"),
                &Body::Post {
                    post: &p,
                    prev: None,
                    next: None,
                    comments: None,
                },
            )
            .unwrap()
    };
    let hcm = render_in("Asia/Ho_Chi_Minh");
    assert!(
        hcm.contains("<time datetime=\"2026-06-11\">Jun 11, 2026</time>"),
        "{hcm}"
    );
    assert_eq!(
        hcm.matches("datetime=\"2026-06-11\"").count(),
        2,
        "post and related"
    );
    let utc = render_in("UTC");
    assert!(utc.contains("<time datetime=\"2026-06-10\">Jun 10, 2026</time>"));
    assert!(render_in("America/New_York").contains("datetime=\"2026-06-10\""));
    for leak in ["Ho_Chi_Minh", "Asia/", "+07", "UTC+", "T01:30", "T11:30"] {
        assert!(!hcm.contains(leak), "{leak} leaked");
    }
    // The structured data keeps the UTC instant, whatever the zone: the same bytes either way.
    assert!(hcm.contains("2026-06-10T18:30:00Z") && utc.contains("2026-06-10T18:30:00Z"));
}

/// Anonymity mode (docs/decisions/2026-12-05-anonymity-mode.md): JSON-LD and
/// `article:published_time` state the UTC day, never the time the post went out.
#[test]
fn anonymity_mode_states_the_day_only() {
    let at = 1_781_116_200; // 2026-06-10 18:30:00 UTC
    let render = |day_only: bool| {
        let p = post("a", "A", at, false);
        let mut s = site();
        s.day_only = day_only;
        load(&theme_files(), &BTreeMap::new())
            .render(
                &s,
                &page("en"),
                &Body::Post {
                    post: &p,
                    prev: None,
                    next: None,
                    comments: None,
                },
            )
            .unwrap()
    };
    let normal = render(false);
    assert!(
        normal.contains("2026-06-10T18:30:00Z"),
        "off keeps the instant"
    );
    let anon = render(true);
    assert!(!anon.contains("18:30"), "{anon}");
    assert!(
        anon.contains("\"datePublished\":\"2026-06-10T00:00:00Z\""),
        "{anon}"
    );
    assert!(
        anon.contains(
            "<meta property=\"article:published_time\" content=\"2026-06-10T00:00:00Z\">"
        ),
        "{anon}"
    );
    assert!(
        anon.contains("<time datetime=\"2026-06-10\">"),
        "the shown day is unchanged"
    );
}

#[test]
fn standfirst_only_for_a_written_excerpt() {
    // Automatic: the excerpt is the first paragraph, shown right below; no standfirst.
    let mut p = post("auto", "Auto", 1_772_668_800, false);
    let html = render_post(&p);
    assert!(
        !html.contains("class=\"standfirst\""),
        "auto excerpt: {html}"
    );
    // It still describes the page.
    assert!(html.contains(
        "<meta name=\"description\" content=\"Some words here and there for the excerpt\">"
    ));
    p.excerpt = Some("What the owner wrote.".into());
    let html = render_post(&p);
    assert!(html.contains("<p class=\"standfirst\">What the owner wrote.</p>"));
    assert!(html.contains("<meta name=\"description\" content=\"What the owner wrote.\">"));
}

#[test]
fn home_has_one_h1_and_pinned_rows_are_h2_and_only_home_says_pinned() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = post("first", "First", 1_772_668_800, false);
    let b = post("second", "Second", 1_740_000_000, true);
    let posts = [&a, &b];
    let home = theme
        .render(
            &site(),
            &page("en"),
            &Body::Home {
                posts: &posts,
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert_eq!(home.matches("<h1").count(), 1, "{home}");
    assert!(home.contains("<h1 class=\"vh\">Plum Notes</h1>"));
    // Pinned rows lead the page under the h1: h2, like the year headings after them.
    assert!(
        home.contains("<h2 class=\"entry-title\">Second</h2>"),
        "{home}"
    );
    assert!(home.contains("<section class=\"year\" aria-labelledby=\"y_2026\">\n<h2 class=\"year-label\" id=\"y_2026\">"));
    assert!(home.contains("class=\"pin\""));
    // Elsewhere a pinned post is just a post.
    let series = Link {
        name: "S".into(),
        url: "/series/s".into(),
    };
    for body in [
        Body::NotFound { recent: &posts },
        Body::Series {
            series: &series,
            description: "",
            posts: &posts,
            prev_url: None,
            next_url: None,
            parts: None,
        },
    ] {
        let html = theme.render(&site(), &page("en"), &body).unwrap();
        assert!(!html.contains("class=\"pin\""), "{html}");
    }
}

#[test]
fn a_list_preloads_the_fonts_of_the_languages_it_shows_and_dates_rows_in_its_own() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let en = post("en", "English", 1_772_668_800, false);
    let mut vi = post("vi", "Ti\u{1ebf}ng Vi\u{1ec7}t", 1_772_668_800, false);
    vi.lang = "vi".into();
    let only_en = [&en];
    let both = [&en, &vi];
    let home = |posts: &[&Post]| {
        theme
            .render(
                &site(),
                &page("en"),
                &Body::Home {
                    posts,
                    older_url: None,
                    newer_url: None,
                    paging: None,
                },
            )
            .unwrap()
    };
    assert!(
        !home(&only_en).contains("inter-vietnamese.woff2\" as=\"font\""),
        "an English list needs no Vietnamese faces"
    );
    let html = home(&both);
    for face in [
        "inter-vietnamese",
        "inter-display-vietnamese",
        "mono-vietnamese",
    ] {
        assert_eq!(
            html.matches(&format!("{face}.woff2\" as=\"font\"")).count(),
            1,
            "{face}"
        );
    }
    // The Vietnamese original's date sits in the English page's meta line: English format.
    assert_eq!(html.matches("Mar 5, 2026").count(), 2, "{html}");
}

#[test]
fn a_missing_page_names_no_canonical_url() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = post("first", "First", 1_772_668_800, false);
    let html = theme
        .render(&site(), &page("en"), &Body::NotFound { recent: &[&a] })
        .unwrap();
    assert!(!html.contains("rel=\"canonical\""), "{html}");
    let home = theme
        .render(
            &site(),
            &page("en"),
            &Body::Home {
                posts: &[&a],
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(home.contains("<link rel=\"canonical\" href=\"https://example.com/\">"));
}

#[test]
fn a_series_prints_its_own_description_never_the_site_tagline() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = post("first", "First", 1_772_668_800, false);
    let posts = [&a];
    let series = Link {
        name: "S".into(),
        url: "/series/s".into(),
    };
    let render = |description: &str| {
        theme
            .render(
                &site(),
                &page("en"),
                &Body::Series {
                    series: &series,
                    description,
                    posts: &posts,
                    prev_url: None,
                    next_url: None,
                    parts: None,
                },
            )
            .unwrap()
    };
    let main = |html: &str| html[html.find("<main").expect("main")..].to_owned();
    let none = render("");
    assert!(!main(&none).contains("list-desc"), "{none}");
    assert!(!main(&none).contains("A test blog."), "{none}");
    // The meta description may still fall back to the tagline.
    assert!(none.contains("<meta name=\"description\" content=\"A test blog.\">"));
    let own = render("About <it>");
    assert!(
        main(&own).contains("<p class=\"list-desc\">About &lt;it&gt;</p>"),
        "{own}"
    );
}

fn render_with(chosen: &[(&str, serde_json::Value)], lang: &str, body: &Body) -> String {
    let chosen: BTreeMap<String, serde_json::Value> = chosen
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect();
    load(&theme_files(), &chosen)
        .render(&site(), &page(lang), body)
        .unwrap()
}

fn foot(html: &str) -> &str {
    html.split("<footer class=\"wrap site-foot\"")
        .nth(1)
        .unwrap()
        .split("</footer>")
        .next()
        .unwrap()
}

#[test]
fn the_credit_line_is_on_by_default_translated_editable_and_can_be_hidden() {
    let a = post("a", "A", 0, false);
    let home = Body::Home {
        posts: &[&a],
        older_url: None,
        newer_url: None,
        paging: None,
    };
    let credit = "<p class=\"foot-credit\">";
    let href = "<a href=\"https://plumblog.stevensdesk.com\">";
    let link = format!("{credit}{href}");
    // Default: on, in the page's language, the project's name the link; before the owner's note.
    let en = render_with(&[], "en", &home);
    let f = foot(&en);
    assert!(
        f.contains(&format!("{credit}Published with {href}plumblog</a></p>")),
        "{f}"
    );
    assert!(f.find("foot-credit").unwrap() < f.find("foot-note").unwrap());
    let vi = render_with(&[], "vi", &home);
    assert!(foot(&vi).contains(&format!(
        "{credit}Xu\u{1ea5}t b\u{1ea3}n b\u{1eb1}ng {href}plumblog</a></p>"
    )));
    // A language that puts the name first keeps its own order.
    let ja = render_with(&[], "ja", &home);
    assert!(
        foot(&ja).contains(&format!(
            "{credit}{href}plumblog</a>\u{3067}\u{516c}\u{958b}</p>"
        )),
        "{}",
        foot(&ja)
    );
    // The owner's words, escaped; the target stays the project.
    let own = render_with(
        &[("credit_text", serde_json::json!("Made with <plumblog>"))],
        "vi",
        &home,
    );
    assert!(foot(&own).contains(&format!("{link}Made with &lt;plumblog&gt;</a></p>")));
    // An empty text is the theme's words, not a hidden line.
    let empty = render_with(&[("credit_text", serde_json::json!(""))], "en", &home);
    assert!(foot(&empty).contains(&format!("Published with {href}plumblog</a>")));
    // Only spaces counts as empty: never a blank link with no name; the owner's words are trimmed.
    let blank = render_with(&[("credit_text", serde_json::json!("   "))], "en", &home);
    assert!(foot(&blank).contains(&format!("{credit}Published with {href}plumblog</a></p>")));
    let padded = render_with(
        &[("credit_text", serde_json::json!("  Mine  "))],
        "en",
        &home,
    );
    assert!(foot(&padded).contains(&format!("{link}Mine</a></p>")));
    // Off: no line, whatever the text.
    let off = render_with(
        &[
            ("credit", serde_json::json!(false)),
            ("credit_text", serde_json::json!("Mine")),
        ],
        "en",
        &home,
    );
    assert!(!foot(&off).contains("foot-credit") && !off.contains("plumblog.stevensdesk.com"));
}

#[test]
fn the_home_description_line_can_be_hidden_and_meta_keeps_it() {
    let a = post("a", "A", 0, false);
    let home = Body::Home {
        posts: &[&a],
        older_url: None,
        newer_url: None,
        paging: None,
    };
    let on = render_with(&[], "en", &home);
    assert!(
        on.contains("<p class=\"intro\">A test blog.</p>"),
        "default on"
    );
    let off = render_with(
        &[("show_description", serde_json::json!(false))],
        "en",
        &home,
    );
    assert!(!off.contains("class=\"intro\""));
    assert!(
        off.contains("A test blog."),
        "the meta description keeps it"
    );
}

#[test]
fn the_byline_can_be_hidden_and_json_ld_keeps_the_author() {
    let mut p = post("by", "By", 1_790_942_400, false);
    p.author = Some(plumblog_render::AuthorRef {
        name: "Mai".into(),
        url: "/author/mai".into(),
    });
    let body = Body::Post {
        post: &p,
        prev: None,
        next: None,
        comments: None,
    };
    let on = render_with(&[], "en", &body);
    assert!(on.contains("<span class=\"byline\">By <a href=\"/author/mai\""));
    let off = render_with(&[("show_author", serde_json::json!(false))], "en", &body);
    assert!(!off.contains("class=\"byline\""));
    assert!(off.contains("\"author\":{\"@type\":\"Person\",\"name\":\"Mai\""));
}

/// `sel` without spaces around `>` or at either end.
fn squash(sel: &str) -> String {
    sel.split('>').map(str::trim).collect::<Vec<_>>().join(">")
}

/// Every rule in `css` as (selector list, declarations), comments dropped.
fn rules(css: &str) -> Vec<(String, String)> {
    let mut text = String::new();
    let mut rest = css;
    while let Some((before, after)) = rest.split_once("/*") {
        text.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, a)| a);
    }
    text.push_str(rest);
    let mut out = Vec::new();
    for chunk in text.split('}') {
        if let Some((head, body)) = chunk.rsplit_once('{') {
            let sel = head.rsplit(['{', ';']).next().unwrap_or_default();
            out.push((sel.to_owned(), body.to_owned()));
        }
    }
    out
}

/// The letter-spacing a rule body sets, if any.
fn tracking(body: &str) -> Option<&str> {
    body.split(';').find_map(|d| {
        d.split_once(':')
            .filter(|(p, _)| p.trim() == "letter-spacing")
            .map(|(_, v)| v.trim())
    })
}

/// Selectors in `css` that tighten letter-spacing, less those the same file resets to 0 in CJK
/// (`<sel>:is(:lang(ja), :lang(zh)) { letter-spacing: 0 }`).
fn tightened(css: &str) -> Vec<String> {
    let all = rules(css);
    let reset: Vec<String> = all
        .iter()
        .filter(|(_, b)| tracking(b) == Some("0"))
        .filter_map(|(s, _)| {
            s.trim()
                .strip_suffix(":is(:lang(ja), :lang(zh))")
                .map(squash)
        })
        .collect();
    all.iter()
        .filter(|(_, b)| tracking(b).is_some_and(|v| v.starts_with('-')))
        .flat_map(|(s, _)| s.split(',').map(squash).collect::<Vec<_>>())
        .filter(|s| !reset.contains(s))
        .collect()
}

#[test]
fn reading_typography_counts_post_spacing_in_lines_and_sets_cjk_apart() {
    let css = load(&theme_files(), &BTreeMap::new()).css().to_owned();
    // One unit for post spacing: the body line.
    assert!(
        css.contains("--ty-line:calc(var(--ty-size) * var(--ty-lh))"),
        "{css}"
    );
    assert!(css.contains(".prose{--space:var(--ty-gap,calc(var(--fs) * 1.275))}"));
    // CJK: no Latin tracking, kinsoku line breaks, a space beside Latin words.
    let cjk = css
        .split(".prose:is(:lang(ja),:lang(zh)){")
        .nth(1)
        .and_then(|r| r.split('}').next())
        .expect("a CJK rule");
    for decl in [
        "letter-spacing:0",
        "line-break:strict",
        "text-autospace:normal",
    ] {
        assert!(cjk.contains(decl), "{decl} in {cjk}");
    }
    // Code keeps its monospace columns (no autospace after a kanji run).
    assert!(css.contains(".prose :is(pre,code,kbd){text-autospace:no-autospace}"));
    // No Latin tracking anywhere in CJK: every selector that tightens letter-spacing, in style.css
    // and in every style option (writer, grid, book, magazine), is named in the reset, which
    // outranks each of them; a list title (.entry > .entry-title) among them. A selector only a
    // style option's markup has (grid cards) is reset in that option's file instead, so the
    // default page names no option class (worker-test list-grid pins that).
    let reset = css
        .split(":is(:lang(ja),:lang(zh)),:is(")
        .nth(1)
        .and_then(|r| {
            r.split("):is(:lang(ja),:lang(zh)){letter-spacing:0}")
                .next()
        })
        .expect("a CJK tracking reset");
    let named: Vec<String> = reset.split(',').map(squash).collect();
    let mut tight = Vec::new();
    for (path, text) in theme_files() {
        if Path::new(&path).extension().is_some_and(|e| e == "css") {
            tight.extend(tightened(&text).into_iter().map(|sel| (path.clone(), sel)));
        }
    }
    assert!(
        tight
            .iter()
            .any(|(p, sel)| p == "styles/writer.css" && sel == ".entry>.entry-title"),
        "the writer list title is found: {tight:?}"
    );
    for (path, sel) in &tight {
        assert!(
            named.contains(sel),
            "{path}: `{sel}` tightens tracking but is not in the CJK reset {named:?}"
        );
    }
    // List markers stay inside the column.
    assert!(
        css.contains("margin-block:0 var(--ty-gap);padding-inline-start:1.4em"),
        "{css}"
    );
}

/// `(step, url, name, count, accessible name's count)` of each word of a cloud, in page order.
fn cloud_words(html: &str) -> Vec<(String, String, String, String, String)> {
    let between = |s: &str, a: &str, b: &str| {
        let rest = &s[s.find(a).expect(a) + a.len()..];
        rest[..rest.find(b).expect(b)].to_owned()
    };
    html.split("<li class=\"cloud-")
        .skip(1)
        .map(|li| {
            (
                li[..1].to_owned(),
                between(li, "<a href=\"", "\""),
                between(li, "<span dir=\"auto\">", "</span>"),
                between(li, "class=\"cloud-n\" aria-hidden=\"true\">", "</span>"),
                between(li, "<span class=\"cloud-sr\"> ", "</span>"),
            )
        })
        .collect()
}

#[test]
fn index_cloud_steps_orders_and_names_every_item() {
    let files = theme_files();
    let chosen = BTreeMap::from([("index_layout".to_owned(), serde_json::json!("cloud"))]);
    let cloud = load(&files, &chosen);
    let list = load(&files, &BTreeMap::new());
    let render = |theme: &Theme, body: &Body| theme.render(&site(), &page("en"), body).unwrap();
    let items = [
        item("One", "/tag/one", "", 1),
        item("Two", "/tag/two", "", 2),
        item("Three", "/tag/three", "", 3),
        item("Six <b>", "/tag/six", "", 6),
    ];
    let reversed: Vec<_> = items.iter().rev().cloned().collect();

    // The default is the list, with neither cloud markup nor its sheet.
    let plain = render(&list, &Body::TagIndex { items: &items });
    assert!(plain.contains("<ul class=\"index-list\">"));
    assert!(
        !plain.contains("cloud"),
        "the list ships nothing of the cloud"
    );

    let html = render(&cloud, &Body::TagIndex { items: &items });
    assert!(html.contains("<ul class=\"cloud\">") && html.contains(".cloud-4"));
    assert!(!html.contains("<ul class=\"index-list\">"));
    let words = cloud_words(&html);
    let mut by_url: Vec<_> = words.clone();
    by_url.sort_by(|a, b| a.3.cmp(&b.3));
    let steps: Vec<_> = by_url.iter().map(|w| w.0.as_str()).collect();
    assert_eq!(steps, ["1", "2", "3", "4"]);
    assert_eq!(by_url[0].4, "1 post");
    assert_eq!(
        by_url[3].4, "6 posts",
        "the count is part of the link's name"
    );
    assert_eq!(by_url[3].2, "Six &lt;b&gt;", "names are escaped");
    // The same words in the same places, whatever order the store gave them.
    let again = render(&cloud, &Body::TagIndex { items: &reversed });
    assert_eq!(cloud_words(&again), words);
    assert_ne!(
        words.iter().map(|w| w.1.as_str()).collect::<Vec<_>>(),
        ["/tag/one", "/tag/two", "/tag/three", "/tag/six"],
        "mixed, not the order given"
    );

    // Series use the same cloud and leave their descriptions to the series page.
    let series = [item("Alone", "/series/alone", "About it.", 7)];
    let html = render(&cloud, &Body::SeriesIndex { items: &series });
    let words = cloud_words(&html);
    assert_eq!(words.len(), 1);
    assert_eq!((words[0].0.as_str(), words[0].4.as_str()), ("2", "7 posts"));
    assert!(!html.contains("About it."));

    // Years keep their order, newest first.
    let years: Vec<_> = [(2026, 26), (2025, 5), (2024, 14), (2023, 1)]
        .into_iter()
        .map(|(year, count)| plumblog_render::YearItem {
            year,
            url: format!("/archive/{year}"),
            count,
        })
        .collect();
    let words = cloud_words(&render(&cloud, &Body::ArchiveIndex { years: &years }));
    let names: Vec<_> = words.iter().map(|w| w.2.as_str()).collect();
    assert_eq!(names, ["2026", "2025", "2024", "2023"]);

    // Nothing to list: an empty list, no error.
    let empty = render(&cloud, &Body::TagIndex { items: &[] });
    assert!(empty.contains("<ul class=\"cloud\">") && cloud_words(&empty).is_empty());
}

/// Spring with the owner's stored values (JSON text, as the store keeps them) and the problems.
fn with_stored(stored: &[(&str, &str)]) -> (Theme, Vec<String>) {
    let files = theme_files();
    let theme = Theme::load(
        &runtime(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/theme/assets",
    )
    .unwrap();
    let stored: Vec<(String, String)> = stored
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    theme.with_options(&stored, &[])
}

const RED_GREEN: &str = r##"{"light":"#ff0000","dark":"#00ff00"}"##;

#[test]
fn frame_off_adds_no_css_whatever_its_width_and_color() {
    let (bare, _) = with_stored(&[]);
    assert!(
        !bare.css().contains("--frame"),
        "nothing of the frame ships by default"
    );
    for stored in [
        vec![("frame", "false")],
        vec![("frame_width", "40")],
        vec![
            ("frame", "false"),
            ("frame_width", "3"),
            ("frame_color", RED_GREEN),
        ],
    ] {
        let (theme, problems) = with_stored(&stored);
        assert!(problems.is_empty(), "{stored:?}: {problems:?}");
        assert_eq!(theme.css(), bare.css(), "{stored:?}: off must cost no byte");
    }
}

#[test]
fn frame_on_ships_its_sheet_after_the_style_with_the_width_and_color() {
    let (bare, _) = with_stored(&[]);
    let (on, problems) = with_stored(&[("frame", "true")]);
    assert!(problems.is_empty(), "{problems:?}");
    let css = on.css();
    let vars = ":root{--frame-width:15;--frame-color:light-dark(#000000,#b8b2b7)}";
    let at = css.find(vars).unwrap_or_else(|| {
        panic!(
            "the defaults go in front of the sheet: ...{}",
            &css[css.len().saturating_sub(600)..]
        )
    });
    assert!(css.find(".wrap").unwrap() < at, "after style.css");
    assert!(css[at..].contains("var(--frame-width)") && css[at..].contains(".cover img"));
    // The color only feeds the sheet: no palette token, and the bare page is a prefix-identical
    // page without the sheet.
    assert!(!css.contains("--c-frame"), "a read color replaces no token");
    assert!(css.len() > bare.css().len());
    let (custom, problems) = with_stored(&[
        ("frame", "true"),
        ("frame_width", "30"),
        ("frame_color", RED_GREEN),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        custom
            .css()
            .contains(":root{--frame-width:30;--frame-color:light-dark(#ff0000,#00ff00)}"),
        "the owner's width and colors"
    );
}

#[test]
fn a_frame_width_or_color_that_does_not_fit_uses_the_default_and_is_reported() {
    let (default_on, _) = with_stored(&[("frame", "true")]);
    for (key, bad) in [
        ("frame_width", "0"),
        ("frame_width", "61"),
        ("frame_width", "12.5"),
        ("frame_width", "\"wide\""),
        ("frame_color", "\"red\""),
        ("frame_color", r##"{"light":"red","dark":"#000000"}"##),
        (
            "frame_color",
            r##"{"light":"#000;}body{display:none","dark":"#000000"}"##,
        ),
        ("frame_color", r##"{"light":"#000000"}"##),
    ] {
        let (theme, problems) = with_stored(&[("frame", "true"), (key, bad)]);
        assert_eq!(problems.len(), 1, "{key}={bad}: {problems:?}");
        assert!(problems[0].contains(&format!("key={key}")), "{problems:?}");
        assert_eq!(
            theme.css(),
            default_on.css(),
            "{key}={bad}: the default is used"
        );
    }
}

/// WCAG contrast of two `#rrggbb` colors.
fn contrast(a: &str, b: &str) -> f64 {
    let lum = |h: &str| {
        let c = |i: usize| {
            let v = f64::from(u8::from_str_radix(&h[i..i + 2], 16).unwrap()) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * c(1) + 0.7152 * c(3) + 0.0722 * c(5)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn the_default_frame_is_black_in_light_and_the_text_a_touch_softer_in_dark() {
    let (on, _) = with_stored(&[("frame", "true")]);
    let css = on.css();
    let pair = |key: &str| -> (String, String) {
        let at = css.find(key).unwrap_or_else(|| panic!("{key} in the css")) + key.len();
        let inner = &css[at..at + css[at..].find(')').unwrap()];
        let (l, d) = inner.split_once(',').unwrap();
        (l.to_owned(), d.to_owned())
    };
    let (light, dark) = pair("--frame-color:light-dark(");
    let (_, bg) = pair("--c-bg:light-dark(");
    let (_, text) = pair("--c-text:light-dark(");
    assert_eq!(light, "#000000", "light mode stays black");
    // The owner's call: in dark mode the frame follows the text, a touch softer. Black on the
    // dark bg was 1.2:1.
    let (frame_on_bg, text_on_bg) = (contrast(&dark, &bg), contrast(&text, &bg));
    assert!(frame_on_bg >= 3.0, "{dark} on {bg}: {frame_on_bg:.2}:1");
    assert!(
        frame_on_bg < text_on_bg && frame_on_bg > 0.6 * text_on_bg,
        "{dark} is near {text}, softer: {frame_on_bg:.2} vs {text_on_bg:.2}"
    );
}

/// A wide formula scrolls in a box of its own, which the script can name for the keyboard; old
/// stored HTML gets the box too.
#[test]
fn a_display_formula_is_boxed_and_the_box_has_a_name() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let mut a = post("first", "First", 0, false);
    a.body.html = "<ol><li><math display=\"block\"><mi>x</mi></math></li></ol>".into();
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: &a,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    let boxed = "<li><span class=\"math-scroll\"><math display=\"block\">";
    assert!(html.contains(boxed), "{html}");
    assert!(html.contains("data-scroll-math=\"Formula, scrolls sideways\""));
}

/// Spring takes its fonts from the typography engine: the page carries the engine's font rules
/// and variables in front of the theme's own CSS, and a refused `[typography]` is a typed
/// problem, not a page with no fonts.
#[test]
fn spring_fonts_come_from_the_engine_and_a_bad_declaration_is_a_typed_problem() {
    let files = theme_files();
    assert!(!files.iter().any(|(p, _)| p == "assets/fonts/faces.css"));
    let html = load(&files, &BTreeMap::new())
        .render(&site(), &page("en"), &Body::NotFound { recent: &[] })
        .unwrap();
    let face = html.find("font-family:Inter-Display-fallback").unwrap();
    let vars = html.find("--ty-head-font:\"Inter Display\"").unwrap();
    let own = html.find("--fs:var(--ty-size").unwrap();
    assert!(
        face < vars && vars < own,
        "faces, engine variables, then the theme"
    );
    assert!(
        html.contains("/theme/assets/fonts/inter-latin.woff2"),
        "font URLs sit under the theme's assets"
    );

    // A refused `[typography]` fails where the engine runs, when `theme.toml` is converted
    // (blog check, push, the Worker's build), with the key and values of the reason.
    let source = files
        .iter()
        .find(|(p, _)| p == "theme.toml")
        .map(|(_, t)| t.clone())
        .unwrap();
    let source = without_style_types(&source);
    let bad = source.replace("font_set = \"writer\"", "font_set = \"nope\"");
    let err = plumblog_render::convert::file("theme.toml", &bad).unwrap_err();
    assert!(err.contains("typography.error.unknown_set"), "{err}");
    // Level 0 alone writes no fonts and is no error: the theme keeps what it has.
    let level0 = source.replace("engine = 1\nfont_set = \"writer\"", "level0 = 1");
    let json = plumblog_render::convert::file("theme.toml", &level0).unwrap();
    assert!(!json.contains("faces_css"), "level 0 writes no fonts");
}

#[test]
fn a_theme_pushed_by_an_older_blog_is_flagged_for_the_missing_engine_output() {
    let files = theme_files();
    let old = Theme::load(
        &common::runtime_older_blog(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/theme/assets",
    )
    .unwrap();
    assert!(old.engine_output_missing());
    assert!(!load(&files, &BTreeMap::new()).engine_output_missing());
}

#[test]
fn a_set_with_no_font_files_is_not_flagged_as_pushed_by_an_older_blog() {
    // `system` has no font files, so no faces: its variables still come out, which is how
    // the loader knows the engine ran.
    let files: Vec<(String, String)> = theme_files()
        .into_iter()
        .map(|(p, t)| {
            let t = if p == "theme.toml" {
                t.replace("font_set = \"writer\"", "font_set = \"system\"")
            } else {
                t
            };
            (p, t)
        })
        .collect();
    let theme = load(&files, &BTreeMap::new());
    assert!(!theme.engine_output_missing());
    let html = theme
        .render(&site(), &page("en"), &Body::NotFound { recent: &[] })
        .unwrap();
    assert!(
        !html.contains("@font-face{font-family:Inter"),
        "no face for a system set"
    );
    assert!(html.contains("--ty-font:"), "its variables are there");
}

#[test]
fn the_editor_takes_its_type_from_the_themes_declaration() {
    let with = |edit: &dyn Fn(&str) -> String| {
        let files: Vec<(String, String)> = theme_files()
            .into_iter()
            .map(|(p, t)| {
                if p == "theme.toml" {
                    (p, edit(&without_style_types(&t)))
                } else {
                    (p, t)
                }
            })
            .collect();
        load(&files, &BTreeMap::new())
    };
    // The writer set: the admin ships its files, so the editor gets the variables only.
    let spring = load(&theme_files(), &BTreeMap::new());
    assert!(
        spring.editor_css().starts_with(":root{--ty-font:Inter"),
        "{}",
        spring.editor_css()
    );
    assert!(
        !spring.editor_css().contains("@font-face"),
        "the admin has those files"
    );
    // Level 0: the declared values, and nothing for the reader.
    let level0 = with(&|t| {
        t.replace(
            "engine = 1\nfont_set = \"writer\"",
            "level0 = 1\nfont = \"Georgia, serif\"\nsize = [18, 20]\nleading = 1.6\nmeasure = 30",
        )
    });
    let css = level0.editor_css();
    assert!(css.contains("--ty-font:Georgia, serif"), "{css}");
    assert!(css.contains("--ty-lh:1.6"), "{css}");
    assert!(css.contains("--ty-measure:"), "{css}");
    assert!(!css.contains("@font-face"), "{css}");
    assert!(
        !level0.css().contains("--ty-lh:1.6"),
        "the reader keeps what the theme styles"
    );
    // A measure the Worker's check would refuse is brought into its range, never lost.
    for (declared, shown) in [("8", "10"), ("150", "100"), ("45", "45")] {
        let t = with(&|t| {
            t.replace(
                "engine = 1\nfont_set = \"writer\"",
                &format!("level0 = 1\nmeasure = {declared}"),
            )
        });
        let css = t.editor_css();
        assert!(
            css.contains(&format!("--ty-measure:calc({shown} * var(--ty-size))")),
            "{declared}: {css}"
        );
    }
    assert_eq!(plumblog_typography::EDITOR_MEASURE_EM, (10.0, 100.0));
    // No `[typography]` at all: the editor keeps the core defaults.
    let none = with(&|t| t.replace("engine = 1\nfont_set = \"writer\"", ""));
    assert_eq!(none.editor_css(), "");
}

#[test]
fn the_editor_takes_the_picked_styles_type() {
    let mut chosen = BTreeMap::new();
    chosen.insert("style".to_owned(), serde_json::json!("book"));
    let book = load(&theme_files(), &chosen);
    let css = book.editor_css();
    assert!(css.contains("Source Serif 4"), "{css}");
    assert!(
        css.contains("@font-face") && css.contains("/theme/assets/fonts/"),
        "Book's faces are not in the admin, so the sheet carries them: {css}"
    );
    // Writer, picked or by default, is the theme's own type: the admin has those files.
    let writer = load(&theme_files(), &BTreeMap::new());
    assert!(writer.editor_css().starts_with(":root{--ty-font:Inter"));
    assert_ne!(writer.editor_css(), css);
}

#[test]
fn the_editor_takes_magazines_type() {
    let mut chosen = BTreeMap::new();
    chosen.insert("style".to_owned(), serde_json::json!("magazine"));
    let css = load(&theme_files(), &chosen).editor_css().to_owned();
    assert!(css.contains("Fraunces"), "{css}");
    assert!(
        css.contains("@font-face") && css.contains("/theme/assets/fonts/"),
        "Magazine's faces are not in the admin, so the sheet carries them: {css}"
    );
}

/// The system-fonts switch reaches the editor: the picked style's sizes with the system set's
/// fonts, and no font files to load.
#[test]
fn the_editor_follows_the_system_fonts_switch() {
    let pick = |style: &str, on: bool| {
        let mut chosen = BTreeMap::new();
        chosen.insert("style".to_owned(), serde_json::json!(style));
        chosen.insert("system_fonts".to_owned(), serde_json::json!(on));
        load(&theme_files(), &chosen).editor_css().to_owned()
    };
    for style in ["writer", "book", "magazine"] {
        let (off, on) = (pick(style, false), pick(style, true));
        assert_ne!(off, on, "{style}: the switch changes the editor's sheet");
        assert!(
            !on.contains("@font-face"),
            "{style}: system set, no files: {on}"
        );
        assert!(
            on.contains("--ty-font:system-ui") || on.contains("--ty-font:-apple-system"),
            "{style}: {on}"
        );
        // The style's own numbers stay.
        let size = |css: &str| {
            css.split("--ty-size:")
                .nth(1)
                .map(|r| r.split(';').next().unwrap_or("").to_owned())
        };
        assert_eq!(size(&off), size(&on), "{style}");
    }
}

/// #746: a list item with its own direction (`dir="auto"`) keeps its marker inside the item when
/// it differs from the list's, so the marker never hangs in the margin the list has no indent on.
#[test]
fn a_list_item_against_its_lists_direction_keeps_its_marker_inside() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = post("first", "First", 1_772_668_800, false);
    let html = theme
        .render(
            &site(),
            &page("en"),
            &Body::Post {
                post: &a,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert!(
        html.contains(
            ".prose :is(ul,ol):dir(ltr) > li:dir(rtl),.prose :is(ul,ol):dir(rtl) > li:dir(ltr){list-style-position:inside}"
        ),
        "mixed-direction marker rule"
    );
    assert!(
        html.contains(".prose li{text-align:start}"),
        "item alignment"
    );
}
