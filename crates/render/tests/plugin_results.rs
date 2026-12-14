//! What plugins' server parts stored reaches pages: `plugins.<name>` in theme templates and
//! `plugin.results` in that plugin's own partials, autoescaped; absent results draw nothing.

mod common;

use common::{Runtime, runtime};
use plumblog_render::{Body, PageInfo, Plugin, PluginResult, PluginResults, Site, Theme};
use serde_json::json;
use std::path::Path;

fn dir_files(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(text) = std::fs::read_to_string(&p) {
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, text));
            }
        }
    }
    out
}

fn spring() -> Vec<(String, String)> {
    dir_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring"))
}

fn hello() -> Vec<(String, String)> {
    dir_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugins/hello"))
}

fn refs(files: &[(String, String)]) -> Runtime {
    runtime(files.iter().map(|(a, b)| (a, b)))
}

/// `files` with `path` replaced by `f(old text)`.
fn edit(
    files: &[(String, String)],
    path: &str,
    f: impl Fn(&str) -> String,
) -> Vec<(String, String)> {
    files
        .iter()
        .map(|(p, t)| (p.clone(), if p == path { f(t) } else { t.clone() }))
        .collect()
}

fn plugin(files: &[(String, String)]) -> Result<Plugin, String> {
    Plugin::load("hello", &refs(files), "/plugin/hello").map_err(|e| e.detail)
}

fn theme_with(files: &[(String, String)], plugins: Vec<Plugin>) -> Result<Theme, String> {
    Theme::load(&refs(files), None, plugins, "/theme/spring").map_err(|e| e.detail)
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

fn home(theme: &Theme, results: &PluginResults) -> plumblog_render::Report {
    theme
        .render_with_results(
            &site(),
            &PageInfo {
                lang: "en".into(),
                canonical: "https://example.com/".into(),
                origin: "https://example.com".into(),
            },
            &Body::Home {
                posts: &[],
                older_url: None,
                newer_url: None,
                paging: None,
            },
            &[],
            results,
        )
        .unwrap()
}

fn results(site: serde_json::Value) -> PluginResults {
    PluginResults::from([(
        "hello".to_owned(),
        PluginResult {
            site: Some(site),
            post: None,
        },
    )])
}

/// The spring theme with the hello plugin on, its footer partial showing `plugin.results`
/// and the theme's base showing `plugins.hello.site.n`.
fn with_results_theme() -> Theme {
    let partial = edit(&hello(), "partials/footer.html", |_| {
        "{% if plugin.results.site %}<p class=\"r\">{{ plugin.results.site.n }}</p>{% endif %}"
            .into()
    });
    let files = edit(&spring(), "templates/base.html", |t| {
        t.replace(
            "{{ slot(\"footer\") }}",
            "{{ slot(\"footer\") }}{% if plugins.hello %}<i class=\"t\">{{ plugins.hello.site.n }}</i>{% endif %}",
        )
    });
    let theme = theme_with(&files, vec![plugin(&partial).unwrap()]).unwrap();
    theme.with_options(&[], &[("hello".into(), Vec::new())]).0
}

#[test]
fn results_reach_the_theme_and_the_plugin_partial_escaped() {
    let theme = with_results_theme();
    let r = home(&theme, &results(json!({ "n": "<b>3</b>" })));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert!(
        r.html.contains("<p class=\"r\">&lt;b&gt;3&lt;/b&gt;</p>"),
        "{}",
        r.html
    );
    assert!(r.html.contains("<i class=\"t\">&lt;b&gt;3&lt;/b&gt;</i>"));
}

#[test]
fn no_results_draw_nothing() {
    let theme = with_results_theme();
    let r = home(&theme, &PluginResults::new());
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert!(!r.html.contains("class=\"r\"") && !r.html.contains("class=\"t\""));
}
