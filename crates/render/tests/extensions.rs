//! Theme options and declarative plugins: schema checks at load, stored values that do not
//! fit, and the fixture plugin (tests/fixtures/plugins/hello) filling the spring theme.

mod common;
mod css_cap;

use common::{Runtime, runtime};
use plumblog_markdown::Rendered;
use plumblog_render::{
    Body, Image, ImageSource, ImageVariant, PageInfo, Plugin, Post, PostImage, Site, Theme,
};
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

fn home(theme: &Theme) -> plumblog_render::Report {
    theme
        .render_reporting(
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
        )
        .unwrap()
}

fn s(k: &str, v: &str) -> (String, String) {
    (k.to_owned(), v.to_owned())
}

#[test]
fn an_enabled_plugin_fills_its_slots_and_ships_its_files() {
    let theme = theme_with(&spring(), vec![plugin(&hello()).unwrap()]).unwrap();
    let (on, problems) = theme.with_options(
        &[],
        &[(
            "hello".into(),
            vec![s("greeting", "\"Hi <b>\""), s("cover", "7")],
        )],
    );
    assert!(problems.is_empty(), "{problems:?}");
    let r = home(&on);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    // Autoescaped like theme text; the text comes from the plugin's own locale.
    assert!(
        r.html
            .contains("<p class=\"hello\">Hi &lt;b&gt; from a plugin #7</p>"),
        "footer"
    );
    assert!(
        r.html
            .contains("<meta name=\"hello\" content=\"Hi &lt;b&gt;\">"),
        "head"
    );
    assert!(
        r.html
            .contains("<script src=\"/plugin/hello/hello.js\" defer></script>")
    );
    assert!(
        on.css().contains(".hello{color:var(--c-accent)}"),
        "css inlined"
    );

    // Disabled: zero bytes of it anywhere.
    let off = home(&theme);
    assert!(!off.html.contains("hello"), "nothing of a disabled plugin");
    let bare = theme_with(&spring(), Vec::new()).unwrap();
    assert_eq!(theme.css(), bare.css());
    assert_eq!(off.html, home(&bare).html);
}

#[test]
fn plugin_values_that_do_not_fit_fall_back_and_are_reported() {
    let theme = theme_with(&spring(), vec![plugin(&hello()).unwrap()]).unwrap();
    let (on, problems) = theme.with_options(
        &[],
        &[
            (
                "hello".into(),
                vec![
                    s("greeting", &format!("\"{}\"", "x".repeat(41))),
                    s("gone", "1"),
                ],
            ),
            ("not-bundled".into(), Vec::new()),
        ],
    );
    let text = problems.join("\n");
    assert!(
        text.contains("option.invalid owner=plugin:hello key=greeting"),
        "{text}"
    );
    assert!(
        text.contains("option.unknown owner=plugin:hello key=gone"),
        "{text}"
    );
    assert!(text.contains("plugin.unknown name=not-bundled"), "{text}");
    assert!(
        home(&on)
            .html
            .contains("<p class=\"hello\">Hello from a plugin</p>"),
        "default"
    );
}

#[test]
fn a_slot_the_theme_lacks_shows_nothing_and_is_reported() {
    // A theme that does not offer the footer slot (and does not call it).
    let files = edit(&spring(), "theme.toml", |t| {
        t.replace(
            "\"before_post\", \"after_post\", \"footer\"]",
            "\"before_post\", \"after_post\"]",
        )
    });
    let files = edit(&files, "templates/base.html", |t| {
        t.replace("{{ slot(\"footer\") }}", "")
    });
    let theme = theme_with(&files, vec![plugin(&hello()).unwrap()]).unwrap();
    let (on, problems) = theme.with_options(&[], &[("hello".into(), Vec::new())]);
    assert_eq!(
        problems,
        ["plugin.slot_missing name=hello slot=footer: theme spring has no such slot"]
    );
    let html = home(&on).html;
    assert!(!html.contains("class=\"hello\""));
    assert!(
        html.contains("<meta name=\"hello\""),
        "its other slot still works"
    );
}

#[test]
fn a_partial_that_fails_while_rendering_is_left_out() {
    let files = edit(&hello(), "partials/footer.html", |_| {
        "{{ plugin.options.greeting | no_such_filter }}".into()
    });
    let theme = theme_with(&spring(), vec![plugin(&files).unwrap()]).unwrap();
    let (on, _) = theme.with_options(&[], &[("hello".into(), Vec::new())]);
    let r = home(&on);
    assert!(
        r.html.contains("<meta name=\"hello\""),
        "page and other partials render"
    );
    assert_eq!(r.problems.len(), 1, "{:?}", r.problems);
    assert!(
        r.problems[0].starts_with("plugin.broken name=hello slot=footer"),
        "{:?}",
        r.problems
    );
}

/// Broken `requires` lists and the message their load must give.
fn bad_requires_cases() -> Vec<(Vec<(String, String)>, &'static str)> {
    vec![
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("version = ", "requires = [\"stats\"]\nversion = ")
            }),
            r#"plugin.requires_invalid name="stats""#,
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace(
                    "version = ",
                    "requires = [\"STATS\", \"STATS\"]\nversion = ",
                )
            }),
            r#"plugin.requires_twice name="STATS""#,
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("version = ", "requires = \"STATS\"\nversion = ")
            }),
            "plugin.toml.json",
        ),
    ]
}

/// Plugins whose `api` range the loader refuses.
fn bad_api_cases() -> Vec<(Vec<(String, String)>, &'static str)> {
    vec![
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("{ min = 1, max = 1 }", "{ min = 2, max = 2 }")
            }),
            r#"api.out_of_range file="plugin.toml" min="2" max="2" api="1""#,
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("{ min = 1, max = 1 }", "\"1\"")
            }),
            "api.malformed",
        ),
    ]
}

/// A broken copy of the fixture and the message its load must give.
fn bad_plugin_cases() -> Vec<(Vec<(String, String)>, &'static str)> {
    let mut cases = bad_requires_cases();
    cases.extend([
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("name = \"hello\"", "name = \"other\"")
            }),
            "plugin.name_mismatch",
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("\"head\", \"footer\"", "\"head\", \"sidebar\"")
            }),
            r#"slot.unknown file="plugin.toml" slot="sidebar""#,
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("assets/hello.css", "../../themes/spring/style.css")
            }),
            "plugin.path_outside",
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("assets/hello.js", "partials/head.html")
            }),
            "plugin.asset_not_in_assets",
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("version = ", "mailer = \"x\"\nversion = ")
            }),
            "unknown field `mailer`",
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("type = \"short_text\"", "type = \"slider\"")
            }),
            "unknown variant `slider`",
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("label = \"options.greeting\"", "label = \"options.nope\"")
            }),
            "\"options.nope\" is not in locales/en.toml",
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("default = \"Hello\"", "default = 3")
            }),
            "options.greeting.default: expected text",
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace("max_len = 40", "max_len = 40\nmin = 1")
            }),
            "min does not apply to short_text",
        ),
        (
            edit(&hello(), "plugin.toml", |t| {
                t.replace(
                    "group = \"main\"\nlabel = \"options.cover\"",
                    "group = \"side\"\nlabel = \"options.cover\"",
                )
            }),
            "has no [groups.side]",
        ),
        (
            edit(&hello(), "partials/footer.html", |_| {
                "{% extends \"base.html\" %}".into()
            }),
            r#"plugin.tag_forbidden path="partials/footer.html" tag="{% extends %}""#,
        ),
        (
            edit(&hello(), "partials/footer.html", |_| "{% if %}".into()),
            "partials/footer.html:",
        ),
        (
            hello()
                .into_iter()
                .filter(|(p, _)| p != "partials/head.html")
                .collect(),
            r#"file.missing path="partials/head.html""#,
        ),
        (
            hello()
                .into_iter()
                .chain([("partials/sidebar.html".to_owned(), String::new())])
                .collect(),
            r#"plugin.partial_no_slot path="partials/sidebar.html""#,
        ),
        (
            hello()
                .into_iter()
                .chain([("worker.js".to_owned(), String::new())])
                .collect(),
            r#"plugin.file_foreign path="worker.js""#,
        ),
    ]);
    cases
}

#[test]
fn partials_cannot_switch_escaping_off() {
    let hostile = "\"</style><script>x</script>\"";
    // Rejected at load with a clear message...
    for (src, want) in [
        (
            "{{ plugin.options.greeting|safe }}",
            r#"plugin.filter_unsafe path="partials/footer.html" filter="safe""#,
        ),
        (
            "{{ plugin.options.greeting | tojson }}",
            r#"plugin.filter_unsafe path="partials/footer.html" filter="tojson""#,
        ),
        (
            "{% autoescape false %}{{ plugin.options.greeting }}{% endautoescape %}",
            r#"plugin.tag_forbidden path="partials/footer.html" tag="{% autoescape %}""#,
        ),
    ] {
        let files = edit(&hello(), "partials/footer.html", |_| src.into());
        let err = plugin(&files).err().unwrap_or_default();
        assert!(err.contains(want), "{src}: {err}");
    }
    // ...and the partial environment lacks them anyway: other spellings render nothing raw.
    for src in [
        "{% filter safe %}{{ plugin.options.greeting }}{% endfilter %}",
        "{% set f = 'safe' %}{{ plugin.options.greeting }}",
        "{{ slot(\"head\") }}",
    ] {
        let files = edit(&hello(), "partials/footer.html", |_| src.into());
        let theme = theme_with(&spring(), vec![plugin(&files).unwrap()]).unwrap();
        let (on, _) = theme.with_options(&[], &[("hello".into(), vec![s("greeting", hostile)])]);
        let r = home(&on);
        assert!(!r.html.contains("<script>x</script>"), "{src}");
        assert!(!r.html.contains("</style><script>"), "{src}");
    }
}

#[test]
fn bad_plugins_do_not_load_and_say_why() {
    let mut cases = bad_plugin_cases();
    cases.extend(bad_api_cases());
    for (files, want) in cases {
        let err = plugin(&files).err().unwrap_or_default();
        assert!(err.contains(want), "want {want:?} in {err:?}");
        assert!(
            err.starts_with("plugins/hello: "),
            "names the folder: {err}"
        );
    }
    let err = Plugin::load("Hello", &refs(&hello()), "/p").err().unwrap();
    assert!(err.detail.contains("plugin.name_invalid"), "{}", err.detail);
}

#[test]
fn bad_theme_option_declarations_fail_at_load() {
    let cases = [
        (
            "type = \"toggle\"",
            "type = \"switch\"",
            "unknown variant `switch`",
        ),
        (
            "default = 55",
            "default = 57",
            "options.excerpt_words.default: 57 is not on the step of 5",
        ),
        ("default = 55", "default = 500", "500 is outside 0..120"),
        (
            "min = 0\nmax = 120",
            "min = 200\nmax = 120",
            "min is above max",
        ),
        (
            "token = \"accent\"",
            "token = \"nope\"",
            "unknown color token \"nope\"",
        ),
        (
            "default = \"writer\"",
            "default = \"poster\"",
            "\"poster\" is not an offered choice",
        ),
        (
            "label = \"options.sidenotes\"",
            "label = \"options.missing\"",
            "\"options.missing\" is not in locales/en.toml",
        ),
        (
            "group = \"reading\"\nlabel = \"options.sidenotes\"",
            "group = \"later\"\nlabel = \"options.sidenotes\"",
            "has no [groups.later]",
        ),
        (
            "[options.sidenotes]",
            "[options.Side-notes]",
            "option keys are lowercase",
        ),
        (
            "label = \"options.list_images\"",
            "label = \"options.list_images\"\nmax = 3",
            "max does not apply to toggle",
        ),
        (
            "icon = \"palette\"",
            "icon = \"Palette Icon\"",
            "icon names are lowercase",
        ),
        (
            "{ value = \"writer\", label = \"options.style_writer\"",
            "{ value = \"writer\", label = \"options.style_writer\", css = \"styles/writer.css\" },\n  { value = \"writer\", label = \"options.style_writer\"",
            "choice \"writer\" twice",
        ),
        (
            "\"after_post\", \"footer\"]",
            "\"after_post\", \"sidebar\"]",
            r#"slot.unknown file="theme.toml" slot="sidebar""#,
        ),
        (
            "api = { min = 1, max = 1 }",
            "api = { min = 2, max = 3 }",
            r#"api.out_of_range file="theme.toml" min="2" max="3" api="1""#,
        ),
        ("api = { min = 1, max = 1 }", "api = 1", "api.malformed"),
        (
            "api = { min = 1, max = 1 }",
            "api = { min = 1 }",
            "api.malformed",
        ),
    ];
    for (from, to, want) in cases {
        let files = edit(&spring(), "theme.toml", |t| {
            assert!(t.contains(from), "fixture text {from:?} moved");
            t.replacen(from, to, 1)
        });
        let err = theme_with(&files, Vec::new()).err().unwrap_or_default();
        assert!(err.contains(want), "{from:?} -> want {want:?} in {err:?}");
    }
}

const COL_SIZES: &str = "(min-width: calc({value}px + 4rem)) {value}px, calc(100vw - 2rem)";

/// A number option `col` that writes `--measure` and the images' `sizes`; `decl` replaces
/// the declaration's tail so a test can break one key.
fn col_files(decl: &str) -> Vec<(String, String)> {
    let mut files = edit(&spring(), "theme.toml", |t| {
        format!(
            "{t}\n[options.col]\ntype = \"number\"\nlabel = \"options.excerpt_words\"\n{decl}\n"
        )
    });
    files.push(("styles/col.css".into(), ":root{--measure:{value}px}".into()));
    files
}

fn col_ok() -> String {
    format!(
        "min = 480\nmax = 1280\nstep = 1\ndefault = 608\ncss = \"styles/col.css\"\nsizes = \"{COL_SIZES}\""
    )
}

fn col_theme() -> Theme {
    theme_with(&col_files(&col_ok()), Vec::new()).unwrap()
}

/// The `sizes` of the body image and of the cover, from a post page with both.
fn image_sizes_in(theme: &Theme) -> (String, String) {
    let mut p = sample_post();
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
    let html = theme
        .render(
            &site(),
            &PageInfo {
                lang: "en".into(),
                canonical: "https://example.com/hello".into(),
                origin: "https://example.com".into(),
            },
            &Body::Post {
                post: &p,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    let sizes_of = |id: &str| {
        let tag = html
            .split("<source")
            .skip(1)
            .find(|s| s.contains(&format!("srcset=\"/media/{id}/")))
            .unwrap_or_else(|| panic!("no source for media {id}"));
        let tag = tag.split('>').next().unwrap();
        let rest = tag.split(" sizes=\"").nth(1).unwrap();
        rest.split('"').next().unwrap().to_owned()
    };
    (sizes_of("3"), sizes_of("9"))
}

#[test]
fn a_number_option_writes_its_css_after_the_style_and_fills_the_sizes() {
    let theme = col_theme();
    let (on, problems) = theme.with_options(&[s("col", "900")], &[]);
    assert!(problems.is_empty(), "{problems:?}");
    let css = on.css();
    let at = css.find("--measure:900px").expect("width css emitted");
    assert!(!css.contains("{value}"), "every placeholder filled");
    // Last of all (no plugin here) and after the chosen style's rules (writer.css), so the
    // width wins over any `--measure` a style sets.
    let writer = css.find("main{--row-gap:").expect("writer style present");
    assert!(writer < at, "width css comes after the style");
    assert!(css.ends_with(":root{--measure:900px}"), "{css}");
    let want = "(min-width: calc(900px + 4rem)) 900px, calc(100vw - 2rem)";
    let (body, cover) = image_sizes_in(&on);
    assert_eq!(body, want);
    // The cover adds its own wide-screen width (spring's post.html, from its `width` option,
    // which this test's `col` option is not: the default 608px column) in front of the same sizes.
    assert_eq!(
        cover,
        format!("(min-width: 60rem) calc(608px + 8rem), {want}")
    );
}

#[test]
fn a_number_at_its_default_or_unset_changes_nothing() {
    let theme = col_theme();
    let bare = theme_with(&spring(), Vec::new()).unwrap();
    for stored in [vec![], vec![s("col", "608")], vec![s("col", "608.0")]] {
        let (on, problems) = theme.with_options(&stored, &[]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(on.css(), bare.css(), "{stored:?}");
        assert_eq!(image_sizes_in(&on), image_sizes_in(&bare), "{stored:?}");
        assert_eq!(post_html(&on, "en"), post_html(&bare, "en"), "{stored:?}");
    }
}

#[test]
fn a_number_that_does_not_fit_uses_the_default_and_is_reported() {
    let theme = col_theme();
    let bare = theme_with(&spring(), Vec::new()).unwrap();
    for bad in ["479", "1281", "600.5", "\"wide\""] {
        let (on, problems) = theme.with_options(&[s("col", bad)], &[]);
        assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
        assert!(
            problems[0].contains("option.invalid owner=theme:spring key=col"),
            "{problems:?}"
        );
        assert_eq!(on.css(), bare.css(), "{bad}");
        assert_eq!(image_sizes_in(&on), image_sizes_in(&bare), "{bad}");
    }
}

#[test]
fn a_number_with_a_stylesheet_or_sizes_must_be_a_checked_whole_range() {
    let ok = col_ok();
    let cases = [
        (ok.replace("min = 480\n", ""), "min and max"),
        (ok.replace("max = 1280\n", ""), "min and max"),
        (ok.replace("min = 480", "min = 480.5"), "whole"),
        (ok.replace("step = 1", "step = 0.5"), "whole"),
        (ok.replace(COL_SIZES, "  "), "empty sizes"),
        (
            ok.replace(COL_SIZES, "calc(100vw - 2rem)"),
            "sizes must contain {value}",
        ),
        (ok.replace("styles/col.css", "../col.css"), "col.css"),
    ];
    for (decl, want) in cases {
        let err = theme_with(&col_files(&decl), Vec::new())
            .err()
            .unwrap_or_default();
        assert!(err.contains(want), "{decl:?}: want {want:?} in {err:?}");
    }
    // sizes alone, without a stylesheet, is fine; so is css alone.
    let sizes_only = ok.replace("css = \"styles/col.css\"\n", "");
    assert!(theme_with(&col_files(&sizes_only), Vec::new()).is_ok());
}

#[test]
fn a_number_stylesheet_without_the_placeholder_does_not_load() {
    let mut files = col_files(&col_ok());
    files.retain(|(p, _)| p != "styles/col.css");
    files.push(("styles/col.css".into(), ":root{--measure:600px}".into()));
    let err = theme_with(&files, Vec::new()).err().unwrap_or_default();
    assert!(err.contains("{value}"), "{err}");
}

#[test]
fn the_placeholder_survives_minifying_after_a_space() {
    let mut files = col_files(&col_ok());
    files.retain(|(p, _)| p != "styles/col.css");
    files.push((
        "styles/col.css".into(),
        "/* c */ .a { margin: 0 {value}px; width: calc({value}px - 1rem) }".into(),
    ));
    let (on, _) = theme_with(&files, Vec::new())
        .unwrap()
        .with_options(&[s("col", "700")], &[]);
    assert!(
        on.css()
            .contains(".a{margin:0 700px;width:calc(700px - 1rem)}"),
        "{}",
        on.css()
    );
}

#[test]
fn a_plugin_number_cannot_set_css_or_sizes() {
    for key in ["css = \"assets/hello.css\"", "sizes = \"{value}px\""] {
        let files = edit(&hello(), "plugin.toml", |t| {
            format!(
                "{t}\n[options.col]\ntype = \"number\"\nlabel = \"options.greeting\"\nmin = 1\nmax = 9\ndefault = 2\n{key}\n"
            )
        });
        let err = plugin(&files).err().unwrap_or_default();
        assert!(err.contains("plugin numbers cannot set"), "{key}: {err}");
    }
}

#[test]
fn stored_theme_values_that_do_not_fit_fall_back_and_are_reported() {
    let theme = theme_with(&spring(), Vec::new()).unwrap();
    let (on, problems) = theme.with_options(
        &[
            s(
                "accent",
                "{\"light\":\"#fff;}body{display:none\",\"dark\":\"#000\"}",
            ),
            s("excerpt_words", "\"many\""),
            s("style", "\"poster\""),
            s("sidenotes", "not json"),
            s("removed_in_an_update", "true"),
        ],
        &[],
    );
    assert_eq!(
        on.css(),
        theme.css(),
        "every value fell back to its default"
    );
    let text = problems.join("\n");
    for want in [
        "option.invalid owner=theme:spring key=accent reason=light \"#fff;}body{display:none\" is not a #hex color",
        "option.invalid owner=theme:spring key=excerpt_words reason=expected a number",
        "option.invalid owner=theme:spring key=style reason=\"poster\" is not an offered choice",
        "option.invalid owner=theme:spring key=sidenotes reason=not JSON",
        "option.unknown owner=theme:spring key=removed_in_an_update",
    ] {
        assert!(text.contains(want), "want {want:?} in\n{text}");
    }
    assert!(
        home(&on).html.contains("<html lang=\"en\""),
        "the page still renders"
    );
}

#[test]
fn whole_numbers_stored_as_floats_still_count() {
    let post = Post {
        url: "/a".into(),
        title: "A".into(),
        lang: "en".into(),
        published_at: 0,
        pinned: false,
        is_page: false,
        excerpt: None,
        body: Rendered {
            excerpt: "one two three four five six seven".into(),
            ..Rendered::default()
        },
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
    };
    let home = |t: &Theme| {
        t.render_reporting(
            &site(),
            &PageInfo {
                lang: "en".into(),
                canonical: "https://example.com/".into(),
                origin: "https://example.com".into(),
            },
            &Body::Home {
                posts: &[&post],
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap()
    };
    let theme = theme_with(&spring(), Vec::new()).unwrap();
    let (int, p1) = theme.with_options(&[s("excerpt_words", "0")], &[]);
    let (float, p2) = theme.with_options(&[s("excerpt_words", "0.0")], &[]);
    assert!(p1.is_empty() && p2.is_empty(), "{p1:?} {p2:?}");
    let (default, _) = theme.with_options(&[], &[]);
    assert_ne!(home(&int).html, home(&default).html, "0 hides excerpts");
    assert_eq!(
        home(&float).html,
        home(&int).html,
        "0.0 is 0, not the default"
    );
    let (frac, p3) = theme.with_options(&[s("excerpt_words", "10.5")], &[]);
    assert_eq!(home(&frac).html, home(&default).html);
    assert!(
        p3.join("\n")
            .contains("option.invalid owner=theme:spring key=excerpt_words reason=10.5"),
        "{p3:?}"
    );
}

#[test]
fn stored_theme_values_reach_templates_and_css() {
    let theme = theme_with(&spring(), Vec::new()).unwrap();
    let (on, problems) = theme.with_options(
        &[
            s("accent", "{\"light\":\"#123456\",\"dark\":\"#abcdef\"}"),
            s("sidenotes", "false"),
        ],
        &[],
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert!(on.css().contains("--c-accent:light-dark(#123456,#abcdef)"));
    assert!(
        !theme.css().contains("#123456"),
        "the loaded theme is untouched"
    );
}

/// Bytes of CSS the spring theme inlines with plugin `name` enabled, or why it does not fit.
/// Same raw cap as `inlined_css_fits_the_budget` in spring.rs: a bundled plugin's share is
/// what the default theme leaves under it. An owner may still enable several plugins and go
/// over (pages are served; the admin will warn), but no single bundled one may.
fn css_with(name: &str, files: &[(String, String)]) -> Result<usize, String> {
    let p = Plugin::load(name, &refs(files), &format!("/plugin/{name}")).map_err(|e| e.detail)?;
    let theme = theme_with(&spring(), vec![p])?;
    let enabled = [(name.to_owned(), Vec::new())];
    let cap = css_cap::css_raw_cap();
    let mut largest = 0;
    for options in css_cap::CONFIGURATIONS {
        let stored: Vec<(String, String)> = options
            .iter()
            .map(|&(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let (on, problems) = theme.with_options(&stored, &enabled);
        if !problems.is_empty() {
            return Err(format!("plugins/{name}: {problems:?}"));
        }
        let len = on.css().len();
        println!("spring + {name} {options:?}: {len} bytes");
        if len >= cap {
            return Err(format!(
                "plugins/{name}: spring + this plugin inline {len} bytes of CSS (cap {cap})"
            ));
        }
        largest = largest.max(len);
    }
    Ok(largest)
}

#[test]
fn every_bundled_plugin_loads_and_fits_the_css_budget_alone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let mut checked = Vec::new();
    for e in std::fs::read_dir(&root).unwrap() {
        let dir = e.unwrap().path();
        if !dir.is_dir() {
            continue;
        }
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        css_with(&name, &dir_files(&dir)).unwrap_or_else(|e| panic!("{e}"));
        checked.push(name);
    }
    println!("bundled plugins checked: {checked:?}");
}

/// The check above passes vacuously while `plugins/` is empty, so prove it on the fixture.
#[test]
fn the_css_budget_check_counts_plugin_css_and_bites() {
    let alone = theme_with(&spring(), Vec::new()).unwrap().css().len();
    let with = css_with("hello", &hello()).unwrap();
    assert!(
        with > alone,
        "the plugin's CSS is counted: {with} > {alone}"
    );
    let heavy = edit(&hello(), "assets/hello.css", |t| {
        let mut rules = t.to_owned();
        for i in 0..css_cap::css_raw_cap() / 20 {
            rules.push_str(".hello-");
            rules.push_str(&i.to_string());
            rules.push_str("{color:red}");
        }
        rules
    });
    let err = css_with("hello", &heavy).unwrap_err();
    assert!(
        err.contains(&format!("bytes of CSS (cap {})", css_cap::css_raw_cap())),
        "{err}"
    );
}

/// The options API refuses what a render would replace by the default, so an owner learns
/// at write time, not from a log line.
#[test]
fn one_value_is_checked_against_the_theme_or_plugin_declaration() {
    let theme = theme_with(&spring(), vec![plugin(&hello()).unwrap()]).unwrap();
    let ok = |p: Option<&str>, k: &str, v: &str| theme.check_option(p, k, v);
    assert_eq!(ok(None, "excerpt_words", "40"), Some(Ok(())));
    assert_eq!(
        ok(None, "accent", r##"{"light":"#123456","dark":"#abcdef"}"##),
        Some(Ok(()))
    );
    for (key, bad) in [
        ("excerpt_words", "121"),
        ("excerpt_words", "41"),
        ("excerpt_words", "\"40\""),
        ("accent", "\"#336699\""),
        ("accent", r##"{"light":"red","dark":"#abcdef"}"##),
        ("style", "\"poster\""),
        ("list_images", "not json"),
    ] {
        let e = ok(None, key, bad).expect("declared").unwrap_err();
        assert!(!e.is_empty(), "{key}={bad}");
    }
    // Undeclared keys and unknown plugins are kept and not read, as before.
    assert_eq!(ok(None, "only_theme", "true"), None);
    assert_eq!(ok(Some("nope"), "x", "1"), None);
    assert_eq!(ok(Some("hello"), "greeting", "\"Hi\""), Some(Ok(())));
    let long = format!("\"{}\"", "x".repeat(41));
    assert!(matches!(ok(Some("hello"), "greeting", &long), Some(Err(_))));
    assert!(matches!(ok(Some("hello"), "greeting", "42"), Some(Err(_))));
}

/// What the admin builds Appearance and plugin tabs from: every declared option with its
/// text in the asked language, English behind a missing key, English for an unknown language.
#[test]
fn declarations_carry_text_in_the_asked_language_with_english_behind() {
    let hello_vi = edit(&hello(), "locales/vi.toml", |t| {
        t.replace("cover = \"Anh bia\"\n", "")
    });
    let theme = theme_with(&spring(), vec![plugin(&hello_vi).unwrap()]).unwrap();
    let decls = |p: Option<&str>, lang: &str| -> serde_json::Value {
        serde_json::from_str(&theme.declarations(p, lang).expect("exists").unwrap()).unwrap()
    };
    let option = |d: &serde_json::Value, key: &str| -> serde_json::Value {
        d["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["key"] == key)
            .cloned()
            .unwrap_or_else(|| panic!("{key} missing"))
    };

    let vi = decls(None, "vi");
    assert_eq!(vi["name"], "spring");
    assert_eq!(vi["version"], "0.2.0");
    assert_eq!(vi["lang"], "vi");
    let style = option(&vi, "style");
    assert_eq!(style["type"], "choice");
    assert_eq!(style["label"], "Ki\u{1ec3}u");
    assert_eq!(style["label_key"], "options.style");
    assert_eq!(style["group"], "look");
    // Drafts are refused on write, so they are not offered (none ships today).
    let values: Vec<_> = style["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["value"].clone())
        .collect();
    assert_eq!(values, ["writer", "book", "magazine"]);
    assert_eq!(vi["groups"][0]["key"], "look");
    assert_eq!(vi["groups"][0]["label"], "Di\u{1ec7}n m\u{1ea1}o");
    assert_eq!(vi["groups"][0]["icon"], "palette");

    // A region tag finds its language; an unknown language gets English and says so.
    assert_eq!(decls(None, "vi-VN")["lang"], "vi");
    let fr = decls(None, "fr");
    assert_eq!(fr["lang"], "en");
    assert_eq!(option(&fr, "sidenotes")["label"], "Notes beside the text");

    let hello = decls(Some("hello"), "vi");
    assert_eq!(hello["name"], "hello");
    assert_eq!(hello["version"], "0.1.0");
    assert_eq!(option(&hello, "greeting")["label"], "Loi chao");
    assert_eq!(option(&hello, "greeting")["max_len"], 40);
    // vi.toml lacks `cover`: that one label falls back to English.
    assert_eq!(option(&hello, "cover")["label"], "Cover");
    assert!(theme.declarations(Some("nope"), "en").is_none());
}

/// The bundled `stats` plugin (plugins/stats): one inline beacon at the end of the body when
/// enabled, nothing when not. The script's behaviour is tested in tools/theme-test.
#[test]
fn the_stats_plugin_puts_one_beacon_at_the_end_of_the_body() {
    let files = dir_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/stats"));
    let stats = Plugin::load("stats", &refs(&files), "/plugin/stats").unwrap();
    let theme = theme_with(&spring(), vec![stats]).unwrap();
    let on = |stored: Vec<(String, String)>| theme.with_options(&[], &[("stats".into(), stored)]).0;

    let r = home(&on(vec![]));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.html.matches("<script>(function(R){").count(), 1);
    assert_eq!(r.html.matches("/_pb/hit").count(), 1);
    let at = r.html.find("<script>(function(R){").unwrap();
    assert!(
        at > r.html.find("</footer>").unwrap(),
        "after the page content"
    );
    assert!(
        r.html[at..]
            .trim_end()
            .ends_with("</script>\n</body>\n</html>")
    );
    assert!(
        r.html.contains("})(1)</script>"),
        "respect_dnt defaults to on"
    );

    let counted = home(&on(vec![s("respect_dnt", "false")]));
    assert!(counted.html.contains("})(0)</script>"));

    // Disabled: not a byte of it.
    let off = home(&theme);
    assert!(!off.html.contains("_pb/hit") && !off.html.contains("<script>(function"));
}

/// `requires` (plugin.toml): optional Worker binding names, kept in order; none by default.
/// Whether they are bound is the Worker's call (crates/worker, `theme_runtime::missing`).
#[test]
fn requires_lists_worker_bindings_and_defaults_to_none() {
    assert!(plugin(&hello()).unwrap().requires().is_empty());
    let files = edit(&hello(), "plugin.toml", |t| {
        t.replace(
            "version = ",
            "requires = [\"STATS\", \"MEDIA\"]\nversion = ",
        )
    });
    let p = plugin(&files).unwrap();
    assert_eq!(p.requires(), ["STATS", "MEDIA"]);
    let theme = theme_with(&spring(), vec![p]).unwrap();
    assert_eq!(theme.plugin_requires("hello"), ["STATS", "MEDIA"]);
    assert!(theme.plugin_requires("nope").is_empty());
    let stats = dir_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/stats"));
    let stats = Plugin::load("stats", &refs(&stats), "/plugin/stats").unwrap();
    assert_eq!(stats.requires(), ["STATS"], "plugins/stats/plugin.toml");
}

// ---- the sample plugins in plugins/ (guides/plugin-writing.md) ----

fn bundled(name: &str) -> Vec<(String, String)> {
    dir_files(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins")
            .join(name),
    )
}

fn load_bundled(name: &str) -> Plugin {
    Plugin::load(name, &refs(&bundled(name)), &format!("/plugin/{name}"))
        .unwrap_or_else(|e| panic!("{}", e.detail))
}

/// Spring with plugin `name` loaded and enabled with `options` (raw JSON values).
fn with_bundled(name: &str, options: &[(&str, &str)]) -> (Theme, Vec<String>) {
    let theme = theme_with(&spring(), vec![load_bundled(name)]).unwrap();
    let stored = options.iter().map(|(k, v)| s(k, v)).collect();
    theme.with_options(&[], &[(name.to_owned(), stored)])
}

fn sample_post() -> Post {
    Post {
        url: "/hello".into(),
        title: "Hello".into(),
        lang: "en".into(),
        published_at: 1_772_668_800,
        pinned: false,
        is_page: false,
        excerpt: None,
        body: Rendered {
            html: "<p>See <a href=\"https://example.org/x\">elsewhere</a>.</p>".into(),
            excerpt: "See elsewhere.".into(),
            reading_minutes: 1,
            ..Rendered::default()
        },
        tags: vec![],
        primary_tag: None,
        cover: None,
        thumb: None,
        media: std::collections::BTreeMap::default(),
        translations: vec![],
        notices: vec![],
        series: None,
        author: None,
        related: vec![],
    }
}

/// The page `theme` renders for the sample post in language `lang`.
fn post_html(theme: &Theme, lang: &str) -> String {
    render_post(theme, lang, &sample_post())
}

fn embed_post_html(theme: &Theme, lang: &str) -> String {
    let mut post = sample_post();
    post.body.has_embed = true;
    render_post(theme, lang, &post)
}

fn render_post(theme: &Theme, lang: &str, post: &Post) -> String {
    let r = theme
        .render_reporting(
            &site(),
            &PageInfo {
                lang: lang.into(),
                canonical: "https://example.com/hello".into(),
                origin: "https://example.com".into(),
            },
            &Body::Post {
                post,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    r.html
}

/// A plugin that is loaded but not enabled adds nothing to any page, CSS included.
fn assert_zero_when_off(name: &str) {
    let off = theme_with(&spring(), vec![load_bundled(name)]).unwrap();
    let bare = theme_with(&spring(), Vec::new()).unwrap();
    assert_eq!(off.css(), bare.css());
    assert_eq!(post_html(&off, "en"), post_html(&bare, "en"));
    assert_eq!(home(&off).html, home(&bare).html);
}

#[test]
fn reading_progress_shows_on_posts_only_with_its_thickness() {
    let (thin, problems) = with_bundled("reading-progress", &[]);
    assert!(problems.is_empty(), "{problems:?}");
    let html = post_html(&thin, "en");
    assert!(html.contains("<div class=\"rp rp-thin\" aria-hidden=\"true\">"));
    assert!(thin.css().contains(".rp{"), "css inlined");
    // The inline script stays under the 1 KB gzip budget (raw bytes here, so stricter).
    let script = html.split("<script>(()=>{var a=").nth(1).unwrap();
    let script = &script[..script.find("</script>").unwrap()];
    assert!(script.len() < 1024, "{} bytes", script.len());
    assert!(
        !home(&thin).html.contains("class=\"rp "),
        "not on the home page"
    );

    let (thick, problems) = with_bundled("reading-progress", &[("thickness", "\"thick\"")]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(post_html(&thick, "en").contains("class=\"rp rp-thick\""));

    // A value outside the choices falls back to the default and is reported.
    let (bad, problems) = with_bundled("reading-progress", &[("thickness", "\"huge\"")]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(post_html(&bad, "en").contains("class=\"rp rp-thin\""));
    assert_zero_when_off("reading-progress");
}

#[test]
fn lightbox_gives_its_script_the_labels_on_posts_only() {
    let (on, problems) = with_bundled("lightbox", &[]);
    assert!(problems.is_empty(), "{problems:?}");
    let en = post_html(&on, "en");
    assert!(en.contains("<div hidden data-lightbox data-t-label=\"Picture viewer\" data-t-close=\"Close\" data-t-prev=\"Previous picture\" data-t-next=\"Next picture\" data-t-count=\"{n} / {total}\" data-t-broken=\"This picture didn&#39;t load.\" data-t-open=\"Open the picture file\"></div>"), "{en}");
    assert!(en.contains("<script src=\"/plugin/lightbox/lightbox.js\" defer></script>"));
    assert!(
        !on.css().contains("dialog.lb"),
        "the viewer's sheet loads only when needed"
    );
    assert!(post_html(&on, "vi").contains("data-t-close=\"\u{110}\u{f3}ng\""));
    assert!(
        !home(&on).html.contains("data-lightbox"),
        "nothing to open on lists"
    );
    assert_zero_when_off("lightbox");
}

#[test]
fn back_to_top_is_translated_and_can_be_limited_to_posts() {
    let (on, problems) = with_bundled("back-to-top", &[]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(home(&on).html.contains("data-btt"), "every page by default");
    let en = post_html(&on, "en");
    assert!(en.contains("<span class=\"btt-text\">Back to top</span>"));
    assert!(en.contains("<script src=\"/plugin/back-to-top/back-to-top.js\" defer></script>"));
    let vi = post_html(&on, "vi");
    assert!(vi.contains("<span class=\"btt-text\">L\u{ea}n \u{111}\u{1ea7}u trang</span>"));

    let (posts, problems) = with_bundled("back-to-top", &[("posts_only", "true")]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(!home(&posts).html.contains("data-btt"));
    assert!(post_html(&posts, "en").contains("data-btt"));
    assert_zero_when_off("back-to-top");
}

#[test]
fn embeds_reserve_space_and_open_frames_only_for_providers_left_on() {
    let mark = plumblog_render::SCRIPT_HOSTS_MARK;
    let (on, problems) = with_bundled("embeds", &[]);
    assert!(problems.is_empty(), "{problems:?}");
    // A page without an embed gets nothing of the plugin's but its CSS.
    let plain = post_html(&on, "en");
    assert!(!plain.contains("embeds.js") && !plain.contains("data-embeds"));
    assert!(!plain.contains("youtube-nocookie"), "no frame host opened");
    let en = embed_post_html(&on, "en");
    assert!(en.contains(".embed[data-provider=youtube]{aspect-ratio:16/9}"));
    assert!(en.contains("data-load=\"near\""));
    assert!(en.contains("data-on=\"youtube vimeo x instagram tiktok facebook spotify \""));
    assert!(en.contains("data-t-youtube=\"YouTube video\""));
    assert!(en.contains("<script src=\"/plugin/embeds/embeds.js\" defer></script>"));
    assert!(embed_post_html(&on, "vi").contains("data-t-youtube=\"Video YouTube\""));
    let all = "open.spotify.com,platform.twitter.com,player.vimeo.com,www.facebook.com,\
               www.instagram.com,www.tiktok.com,www.youtube-nocookie.com";
    assert!(
        en.ends_with(&format!("{mark}|{all}-->")),
        "{}",
        &en[en.len() - 200..]
    );

    let (some, problems) = with_bundled("embeds", &[("x", "false"), ("load", "\"click\"")]);
    assert!(problems.is_empty(), "{problems:?}");
    let html = embed_post_html(&some, "en");
    assert!(
        !html.contains("data-provider=x]"),
        "no space kept for a provider that is off"
    );
    assert!(html.contains("data-on=\"youtube vimeo instagram tiktok facebook spotify \""));
    assert!(html.contains("data-load=\"click\""));
    assert!(
        !html.contains("platform.twitter.com"),
        "its frame host stays closed"
    );
    assert_zero_when_off("embeds");
}

#[test]
fn a_frames_toggle_must_name_a_toggle_option() {
    let files = edit(&hello(), "plugin.toml", |t| {
        format!("{t}\n[capabilities]\nframes = [{{ host = \"a.example\", when = \"nope\" }}]\n")
    });
    let e = plugin(&files).err().expect("an unknown toggle is refused");
    assert!(e.contains("nope"), "{e}");
}

#[test]
fn demo_bar_links_the_admin_the_tour_and_github_in_both_languages() {
    let (on, problems) = with_bundled("demo-bar", &[]);
    assert!(problems.is_empty(), "{problems:?}");
    let en = home(&on).html;
    assert!(en.contains("<nav class=\"demo-bar\" aria-label=\"Demo site links\">"));
    for link in [
        "<a class=\"demo-bar-main\" href=\"/admin/\">Admin<span class=\"demo-bar-go\" aria-hidden=\"true\">&rarr;</span></a>",
        "<a href=\"/the-feature-tour\">Feature tour</a>",
        "https://github.com/joiha-steven/plumblog",
    ] {
        assert!(en.contains(link), "{link}");
    }
    assert!(post_html(&on, "vi").contains("Tham quan</a>"));
    assert_zero_when_off("demo-bar");
}

#[test]
fn external_links_hands_its_text_and_setting_to_the_script() {
    let (on, problems) = with_bundled("external-links", &[]);
    assert!(problems.is_empty(), "{problems:?}");
    let html = post_html(&on, "en");
    assert!(html.contains("<span hidden data-ext-links data-label=\"opens another site\"></span>"));
    assert!(
        html.contains("<script src=\"/plugin/external-links/external-links.js\" defer></script>")
    );
    assert!(post_html(&on, "vi").contains("data-label=\"m\u{1edf} m\u{1ed9}t trang kh\u{e1}c\""));

    let (tab, problems) = with_bundled("external-links", &[("new_tab", "true")]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(post_html(&tab, "en").contains("data-label=\"opens another site\" data-new-tab>"));
    assert_zero_when_off("external-links");
}

#[test]
fn bundled_plugins_have_a_readme_and_a_description_in_both_languages() {
    for name in [
        "reading-progress",
        "back-to-top",
        "external-links",
        "custom-css",
        "custom-html",
        "demo-bar",
        "weekly-backup",
        "embeds",
        "lightbox",
    ] {
        let files = bundled(name);
        assert!(
            files.iter().any(|(p, _)| p == "README.md"),
            "{name}: README"
        );
        for lang in ["en", "vi"] {
            let path = format!("locales/{lang}.toml");
            let text = &files.iter().find(|(p, _)| *p == path).unwrap().1;
            assert!(
                text.contains("[meta]\nname = \"") && text.contains("\ndescription = \""),
                "{name}/{lang}: [meta] name and description"
            );
        }
    }
}

/// The installed list shows author from the manifest and description from `meta.description`
/// in the asked language; English behind a missing language, `None` when nothing says one.
#[test]
fn author_and_description_come_from_manifest_and_locales() {
    let theme = theme_with(&spring(), vec![plugin(&hello()).unwrap()]).unwrap();
    assert_eq!(theme.author(), Some("plumblog"));
    assert!(
        theme
            .description("vi")
            .unwrap()
            .starts_with("M\u{1eab}u nh\u{1eb9}")
    );
    assert!(theme.description("fr").unwrap().starts_with("A calm"));
    let metas = |lang: &str| theme.plugin_meta(lang);
    let en = &metas("en")[0];
    assert_eq!(en.name, "hello");
    assert_eq!(en.author.as_deref(), Some("Test Author"));
    assert_eq!(en.description.as_deref(), Some("Says hello."));
    assert_eq!(
        metas("vi-VN")[0].description.as_deref(),
        Some("Hello in vi.")
    );
    assert_eq!(metas("fr")[0].description.as_deref(), Some("Says hello."));
    // The human name is `meta.name`, English behind a language that lacks it.
    assert_eq!(en.title.as_deref(), Some("Hello"));
    assert_eq!(metas("vi")[0].title.as_deref(), Some("Hello"));
    assert_eq!(theme.title("vi").as_deref(), Some("Spring"));

    // No author, no description: both are None.
    let bare = edit(&hello(), "plugin.toml", |t| {
        t.replace("author = \"Test Author\"\n", "")
    });
    let bare = edit(&bare, "locales/en.toml", |t| {
        t.replace(
            "[meta]\nname = \"Hello\"\ndescription = \"Says hello.\"\n",
            "",
        )
    });
    let bare = edit(&bare, "locales/vi.toml", |t| {
        t.replace("[meta]\ndescription = \"Hello in vi.\"\n", "")
    });
    let p = plugin(&bare).unwrap();
    assert_eq!(
        (p.author(), p.description("en"), p.title("en")),
        (None, None, None)
    );
}

/// JSON string literal of `text`, as the store keeps an option value.
fn json_str(text: &str) -> String {
    serde_json::to_string(text).unwrap()
}

/// Enabled with every field empty, a code plugin renders the page byte for byte as without it.
fn assert_zero_when_empty(name: &str) {
    let (on, problems) = with_bundled(name, &[]);
    assert!(problems.is_empty(), "{problems:?}");
    let bare = theme_with(&spring(), Vec::new()).unwrap();
    assert_eq!(on.css(), bare.css());
    assert_eq!(post_html(&on, "en"), post_html(&bare, "en"));
    assert_eq!(home(&on).html, home(&bare).html);
}

#[test]
fn custom_css_goes_after_the_theme_css_and_cannot_close_its_style() {
    let css = "main > p { color: \"red\" } a::after { content: '</STYLE><script>x()</script>' }";
    let (on, problems) = with_bundled("custom-css", &[("css", &json_str(css))]);
    assert!(problems.is_empty(), "{problems:?}");
    let html = post_html(&on, "en");
    // Raw: `>` and quotes reach CSS unescaped; the closing tag is broken, so the script is
    // text inside the one style element.
    let want = "<style>main > p { color: \"red\" } a::after { content: '<\\/STYLE><script>x()</script>' }</style>";
    assert!(html.contains(want), "{html}");
    assert_eq!(html.matches("</style>").count(), 2, "the theme's and ours");
    let theme_css = html.find("<style>").unwrap();
    assert!(
        html.find(want).unwrap() > theme_css,
        "after the theme's CSS"
    );
    assert!(html.find(want).unwrap() < html.find("</head>").unwrap());
    assert!(home(&on).html.contains(want), "every reader page");
    // Every case and repeat of the closing tag, and nothing else touched.
    assert_eq!(
        plumblog_render::options::style_text("a</style>b</Style c</sTyLe"),
        "a<\\/style>b<\\/Style c<\\/sTyLe"
    );
    assert_eq!(
        plumblog_render::options::style_text("a < /style"),
        "a < /style"
    );
    assert_zero_when_empty("custom-css");
    assert_zero_when_off("custom-css");
}

#[test]
fn custom_html_fills_head_body_start_and_body_end_as_is() {
    let head = "<meta name=\"x-test\" content=\"1\"><script>window.H=1</script>";
    let start = "<div id=\"banner\">Hi & welcome</div>";
    let end = "<script src=\"https://example.org/a.js\" async></script>";
    let (on, problems) = with_bundled(
        "custom-html",
        &[
            ("head", &json_str(head)),
            ("start", &json_str(start)),
            ("tail", &json_str(end)),
        ],
    );
    assert!(problems.is_empty(), "{problems:?}");
    for html in [post_html(&on, "en"), home(&on).html] {
        let at = |needle: &str| {
            html.find(needle)
                .unwrap_or_else(|| panic!("{needle}: {html}"))
        };
        assert!(at(head) < at("</head>"));
        assert!(at(head) > at("<style>"), "after the theme's CSS");
        assert!(at("<body>") < at(start) && at(start) < at("<header"));
        assert!(at("</footer>") < at(end) && at(end) < at("</body>"));
        assert!(!html.contains("preview"), "no preview note on reader pages");
    }
    // Only one field set: the others add nothing.
    let (one, _) = with_bundled("custom-html", &[("tail", &json_str(end))]);
    let bare = theme_with(&spring(), Vec::new()).unwrap();
    // Owner code may frame any host: the page says so to the Worker's policy (`|*`).
    let one_html = post_html(&one, "en");
    let mark = format!("{}|*-->", plumblog_render::SCRIPT_HOSTS_MARK);
    assert!(
        one_html.ends_with(&mark),
        "frames stay open while owner code is on the page"
    );
    assert_eq!(
        one_html.replace(&format!("\n{end}"), "").replace(&mark, ""),
        post_html(&bare, "en")
    );
    assert_zero_when_empty("custom-html");
    assert_zero_when_off("custom-html");
}

#[test]
fn the_preview_leaves_custom_html_out_and_keeps_custom_css() {
    let theme = theme_with(
        &spring(),
        vec![load_bundled("custom-css"), load_bundled("custom-html")],
    )
    .unwrap();
    let (on, problems) = theme.with_options(
        &[],
        &[
            (
                "custom-css".into(),
                vec![s("css", &json_str("body{color:red}"))],
            ),
            (
                "custom-html".into(),
                vec![s("head", &json_str("<script>steal()</script>"))],
            ),
        ],
    );
    assert!(problems.is_empty(), "{problems:?}");
    let preview = post_html(&on.for_preview(), "en");
    assert!(!preview.contains("steal()"), "{preview}");
    assert!(preview.contains("<style>body{color:red}</style>"));
    assert!(preview.contains("Custom HTML is on but not shown in the preview."));
    assert!(
        post_html(&on.for_preview(), "vi")
            .contains("HTML tu\u{1ef3} ch\u{1ec9}nh \u{111}ang b\u{1ead}t")
    );
    // The reader page itself is unchanged by making a preview copy.
    assert!(post_html(&on, "en").contains("<script>steal()</script>"));
    // Nothing set: no note either.
    let (empty, _) = theme.with_options(&[], &[("custom-html".into(), vec![])]);
    assert!(!post_html(&empty.for_preview(), "en").contains("preview"));
}

#[test]
fn a_format_is_for_plugin_long_text_only_and_values_are_capped() {
    let with = |toml: &str| {
        let mut files = bundled("custom-css");
        for (p, text) in &mut files {
            if p == "plugin.toml" {
                *text = text.replace("\nformat = \"css\"\n", &format!("\n{toml}\n"));
            }
        }
        Plugin::load("custom-css", &refs(&files), "/plugin/custom-css").map_err(|e| e.detail)
    };
    assert!(with("format = \"css\"\nmax_len = 65536").is_ok());
    assert!(
        with("format = \"css\"\nmax_len = 65537")
            .err()
            .unwrap()
            .contains("at most 65536")
    );
    assert!(with("format = \"js\"").is_err(), "unknown format");
    // A theme cannot declare one.
    let theme = edit(&spring(), "theme.toml", |t| {
        format!(
            "{t}\n[options.raw]\ntype = \"long_text\"\nformat = \"html\"\nlabel = \"options.width\"\ndefault = \"\"\n"
        )
    });
    let err = theme_with(&theme, Vec::new()).err().unwrap();
    assert!(err.contains("only plugins can set format"), "{err}");
    // The cap holds on write: 64K characters pass, one more is refused.
    let t = theme_with(&spring(), vec![load_bundled("custom-css")]).unwrap();
    let ok = json_str(&"a".repeat(65_536));
    let long = json_str(&"a".repeat(65_537));
    assert_eq!(t.check_option(Some("custom-css"), "css", &ok), Some(Ok(())));
    assert!(
        t.check_option(Some("custom-css"), "css", &long)
            .unwrap()
            .is_err()
    );
    assert_eq!(
        t.plugin_option_format("custom-css", "css"),
        Some(plumblog_render::options::Format::Css)
    );
}

#[test]
fn a_missing_api_still_loads() {
    let plugin_files = edit(&hello(), "plugin.toml", |t| {
        t.replace("api = { min = 1, max = 1 }\n", "")
    });
    assert!(plugin(&plugin_files).is_ok());
    let theme_files = edit(&spring(), "theme.toml", |t| {
        t.replace("api = { min = 1, max = 1 }\n", "")
    });
    assert!(theme_with(&theme_files, Vec::new()).is_ok());
}

#[test]
fn a_toggle_sheet_and_what_it_reads_are_checked() {
    let frame = |from: &str, to: &str| {
        theme_with(
            &edit(&spring(), "theme.toml", |t| t.replacen(from, to, 1)),
            Vec::new(),
        )
    };
    assert!(frame("", "").is_ok());
    let reads = "reads = [\"frame_width\", \"frame_color\"]";
    let default = "default = { light = \"#000000\", dark = \"#b8b2b7\" }";
    let cases = [
        (
            "css = \"styles/frame.css\"\n",
            String::new(),
            "reads needs css",
        ),
        (reads, "reads = [\"nope\"]".to_owned(), "no such option"),
        (
            reads,
            "reads = [\"credit\"]".to_owned(),
            "only numbers and colors",
        ),
        (reads, "reads = [\"frame\"]".to_owned(), "no such option"),
        (
            default,
            format!("token = \"accent\"\n{default}"),
            "replaces no token",
        ),
        (
            "css = \"styles/frame.css\"",
            "css = \"../frame.css\"".to_owned(),
            "frame.css",
        ),
        // A number it reads must be bounded.
        (
            "min = 1\nmax = 60\n",
            "min = 1\n".to_owned(),
            "needs min and max",
        ),
    ];
    for (from, to, want) in cases {
        let err = frame(from, &to).err().unwrap_or_default();
        assert!(err.contains(want), "{from:?}: want {want:?} in {err:?}");
    }
}

#[test]
fn a_wrong_typed_inline_scripts_declaration_never_stops_a_plugin_from_loading() {
    // Only an install is held to the declaration (`package_problems`); one already installed
    // must keep loading whatever the manifest says.
    for bad in ["\"1\"", "1.5", "-1", "true", "99999999999"] {
        let files = edit(&hello(), "plugin.toml", |t| {
            format!("{t}\n[capabilities]\ninline_scripts = {bad}\n")
        });
        assert!(plugin(&files).is_ok(), "{bad}");
    }
}

#[test]
fn an_enabled_plugin_that_declares_hosts_has_them_named_at_the_end_of_the_page() {
    // The Worker reads this comment for the reader script policy and removes it before serving.
    let files = edit(&hello(), "plugin.toml", |t| {
        format!("{t}\n[capabilities]\nhosts = [\"cdn.example.com\"]\n")
    });
    let theme = theme_with(&spring(), vec![plugin(&files).unwrap()]).unwrap();
    let (on, problems) = theme.with_options(&[], &[("hello".into(), vec![])]);
    assert!(problems.is_empty(), "{problems:?}");
    let html = home(&on).html;
    assert!(
        html.ends_with(&format!(
            "{}cdn.example.com|-->",
            plumblog_render::SCRIPT_HOSTS_MARK
        )),
        "{}",
        &html[html.len().saturating_sub(120)..]
    );
    assert!(
        !home(&theme).html.contains("pb-script-hosts"),
        "a disabled plugin names nothing"
    );
}

#[test]
fn a_posts_body_sits_between_the_untrusted_marks_and_cannot_close_them() {
    // The Worker's script policy reads nothing between the marks (pages/script_policy.rs).
    let mut post = sample_post();
    post.body.html = "<p>x</p><!--/pb-u--><script>evil()</script><!--pb-u-->".into();
    let theme = theme_with(&spring(), Vec::new()).unwrap();
    let html = theme
        .render(
            &site(),
            &PageInfo {
                lang: "en".into(),
                canonical: "https://example.com/hello".into(),
                origin: "https://example.com".into(),
            },
            &Body::Post {
                post: &post,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    let open = html.find(plumblog_render::UNTRUSTED_OPEN).expect("opened");
    let close = html.find(plumblog_render::UNTRUSTED_CLOSE).expect("closed");
    assert!(open < close);
    assert!(
        html[open..close].contains("<script>evil()</script>"),
        "the body is inside the marks"
    );
    assert_eq!(
        html.matches(plumblog_render::UNTRUSTED_CLOSE).count(),
        1,
        "the body's own mark text is defused"
    );
}
