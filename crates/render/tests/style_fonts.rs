//! A style choice's own type (`[typography.styles.<option>.<value>]`): the converter writes it
//! under `fonts.by_style`, the renderer uses it while that choice is picked, and a theme that
//! names none renders exactly as before.

mod common;

use common::runtime;
use plumblog_render::{Body, PageInfo, Site, Theme};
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

/// Spring with `extra` appended to its `[typography]` table (a `[typography.styles...]` table).
fn spring_with(extra: &str) -> Vec<(String, String)> {
    theme_files()
        .into_iter()
        .map(|(p, t)| {
            if p == "theme.toml" {
                (p, format!("{t}\n{extra}\n"))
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
    let src = format!("{src}\n{SYSTEM_WRITER}");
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
        format!("{t}\n{extra}\n")
    };
    let unknown = src("[typography.styles.style.book]\nfont_set = \"nope\"\n");
    assert!(plumblog_render::convert::typography_error(&unknown).is_some());
    let json = plumblog_i18n::toml_to_json(&unknown).unwrap();
    assert!(plumblog_render::convert::with_typography(&unknown, &json).is_err());
    let not_a_table = src("[typography.styles]\nstyle = 3\n");
    let json = plumblog_i18n::toml_to_json(&not_a_table).unwrap();
    assert!(plumblog_render::convert::with_typography(&not_a_table, &json).is_err());
}

#[test]
fn each_style_preloads_only_its_own_fonts() {
    // Magazine is a draft (not pickable), so the test offers it.
    let both: Vec<_> = spring_with("[typography.styles.style.magazine]\nfont_set = \"system\"\n")
        .into_iter()
        .map(|(p, t)| (p, t.replace(", draft = true", "")))
        .collect();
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
