//! Spring's pushed document stores the font rules its styles share once (`fonts.faces_pool`,
//! `plumblog_render::face_pool`). Everything a reader or the editor gets from it must stay
//! byte-identical to the document written before, which kept every style's rules whole.

mod common;

use common::runtime;
use plumblog_render::{Body, PageInfo, Site, Theme, ThemeFiles};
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

/// The files with `theme.toml.json` replaced.
struct Swapped<'a, T: ThemeFiles>(&'a T, String);

impl<T: ThemeFiles> ThemeFiles for Swapped<'_, T> {
    fn read(&self, path: &str) -> Option<&str> {
        if path == "theme.toml.json" {
            return Some(&self.1);
        }
        self.0.read(path)
    }
    fn paths(&self) -> Vec<&str> {
        self.0.paths()
    }
}

/// The manifest as it was written before the pool: every style's rules whole, no `faces_pool`.
fn legacy(manifest: &str) -> String {
    let mut doc: serde_json::Value = serde_json::from_str(manifest).unwrap();
    let theme = doc["fonts"]["faces_css"].as_str().unwrap().to_owned();
    let pool: Vec<String> = serde_json::from_value(doc["fonts"]["faces_pool"].clone()).unwrap();
    doc["fonts"].as_object_mut().unwrap().remove("faces_pool");
    for (_, style) in doc["fonts"]["by_style"].as_object_mut().unwrap() {
        if let Some(css) = style["faces_css"].as_str() {
            style["faces_css"] = plumblog_render::face_pool::expand(css, &theme, &pool).into();
        }
    }
    doc.to_string()
}

fn load(files: &impl ThemeFiles, chosen: &[(&str, serde_json::Value)]) -> Theme {
    let theme = Theme::load(files, None, Vec::new(), "/theme/assets").unwrap();
    let stored: Vec<(String, String)> = chosen
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.to_string()))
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

#[test]
fn the_pooled_document_reads_back_byte_identical_and_is_smaller() {
    let new = runtime(theme_files());
    let manifest = new.read("theme.toml.json").unwrap().to_owned();
    let old_manifest = legacy(&manifest);
    assert!(
        manifest.len() + 7_000 < old_manifest.len(),
        "{} vs {}",
        manifest.len(),
        old_manifest.len()
    );
    let old = Swapped(&new, old_manifest);
    let looks: Vec<Vec<(&str, serde_json::Value)>> = ["writer", "book", "magazine"]
        .into_iter()
        .flat_map(|s| {
            [false, true].map(|sys| {
                vec![
                    ("style", serde_json::json!(s)),
                    ("system_fonts", serde_json::json!(sys)),
                ]
            })
        })
        .collect();
    for look in &looks {
        let (a, b) = (load(&new, look), load(&old, look));
        assert_eq!(a.css(), b.css(), "{look:?}: reader css");
        assert_eq!(a.editor_css(), b.editor_css(), "{look:?}: editor css");
        for lang in ["en", "vi", "ja", "ru", "el", "ar"] {
            let page = PageInfo {
                lang: lang.into(),
                canonical: "https://example.com/".into(),
                origin: "https://example.com".into(),
            };
            let body = || Body::Home {
                posts: &[],
                older_url: None,
                newer_url: None,
                paging: None,
            };
            let (ha, hb) = (
                a.render(&site(), &page, &body()).unwrap(),
                b.render(&site(), &page, &body()).unwrap(),
            );
            assert_eq!(ha, hb, "{look:?} {lang}: home page");
        }
    }
}

#[test]
fn a_document_from_before_the_pool_still_loads() {
    let new = runtime(theme_files());
    let old = Swapped(&new, legacy(new.read("theme.toml.json").unwrap()));
    let book = load(&old, &[("style", serde_json::json!("book"))]);
    assert!(book.css().contains("Source Serif 4"));
}
