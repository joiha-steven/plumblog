//! Stored theme options reaching rendered pages through the store (in-memory here; D1 in
//! tools/worker-test/options.test.mjs).

use super::db::{Db, ExtSource};
use super::sample::SampleSource;
use super::tests_support::run;
use super::{Outcome, render};
use plumblog_store::memory::MemoryStore;
use plumblog_store::{OptionOwner, PluginState, SettingsStore};

fn page(db: &MemoryStore, path: &str) -> String {
    match run(render(SampleSource::get(), &Db(db), &Db(db), path, "")).unwrap() {
        Outcome::Page { body, .. } => body,
        Outcome::Redirect(to)
        | Outcome::Stored(to)
        | Outcome::TempRedirect(to)
        | Outcome::ExternalRedirect(to) => {
            panic!("{path} redirected to {to}")
        }
    }
}

fn put(db: &MemoryStore, key: &str, json: &str) {
    run(db.put_option(OptionOwner::Theme, "spring", key, json, 1)).unwrap();
}

fn enable(db: &MemoryStore, name: &str) {
    let state = PluginState {
        id: name.to_owned(),
        enabled: true,
        disabled_reason: None,
        updated_at: 1,
    };
    run(db.put_plugin(state)).unwrap();
}

#[test]
fn bundled_plugins_load_in_the_worker_and_cost_nothing_until_enabled() {
    // The embedded theme loads every bundled folder (a README.md there would fail the load).
    let post = "/first-post";
    let off = page(&MemoryStore::default(), post);
    for marker in ["data-btt", "class=\"rp ", "data-ext-links"] {
        assert!(!off.contains(marker), "{marker}");
    }
    let db = MemoryStore::default();
    for name in ["reading-progress", "back-to-top", "external-links"] {
        enable(&db, name);
    }
    put_plugin_option(&db, "reading-progress", "thickness", "\"thick\"");
    let on = page(&db, post);
    assert!(on.contains("class=\"rp rp-thick\""), "reading-progress");
    assert!(on.contains("data-btt"), "back-to-top");
    assert!(on.contains("data-ext-links"), "external-links");
    assert!(on.contains(&format!(
        "{}/external-links.js",
        super::plugin_assets_url("external-links")
    )));
    assert!(!page(&db, "/").contains("class=\"rp "), "posts only");
}

fn put_plugin_option(db: &MemoryStore, plugin: &str, key: &str, json: &str) {
    run(db.put_option(OptionOwner::Plugin, plugin, key, json, 1)).unwrap();
}

#[test]
fn stored_options_change_the_page_and_bump_the_version() {
    let db = MemoryStore::default();
    let before = page(&db, "/");
    let v0 = run(Db(&db).content_version()).unwrap();
    assert!(before.contains("<p class=\"excerpt\">"));
    put(&db, "excerpt_words", "0");
    put(
        &db,
        "accent",
        "{\"light\":\"#123456\",\"dark\":\"#abcdef\"}",
    );
    assert!(
        run(Db(&db).content_version()).unwrap() > v0,
        "cache keys change"
    );
    let after = page(&db, "/");
    // 0 hides cut excerpts; ones the author wrote stay.
    let excerpts = |html: &str| html.matches("<p class=\"excerpt\">").count();
    assert!(
        excerpts(&after) < excerpts(&before),
        "{} -> {}",
        excerpts(&before),
        excerpts(&after)
    );
    assert!(after.contains("--c-accent:light-dark(#123456,#abcdef)"));
}

#[test]
fn a_bad_stored_value_never_breaks_a_page() {
    let db = MemoryStore::default();
    let default = page(&db, "/");
    put(&db, "excerpt_words", "\"lots\"");
    put(
        &db,
        "accent",
        "{\"light\":\"red}body{display:none\",\"dark\":\"#000\"}",
    );
    put(&db, "style", "\"magazine\"");
    assert_eq!(
        page(&db, "/"),
        default,
        "every value fell back to its default"
    );
}

/// The store answers the content version but fails option and plugin reads.
struct Flaky;

impl ExtSource for Flaky {
    fn content_version(&self) -> impl Future<Output = Result<u64, String>> {
        std::future::ready(Ok(7))
    }
    fn render_options(
        &self,
        _: &str,
        _: &[&str],
    ) -> impl Future<Output = Result<plumblog_store::RenderOptions, String>> {
        std::future::ready(Err("d1 timeout".to_owned()))
    }
    fn comments(
        &self,
        _: &super::source::StoredPost,
        _: &str,
    ) -> impl Future<Output = Result<Option<plumblog_render::Comments>, String>> {
        std::future::ready(Err("d1 timeout".to_owned()))
    }
}

#[test]
fn a_failed_option_read_serves_defaults_that_nothing_caches() {
    let db = MemoryStore::default();
    for path in ["/", "/reading-on-screens", "/feed.xml", "/no-such-page"] {
        let out = run(render(SampleSource::get(), &Flaky, &Db(&db), path, "")).unwrap();
        let Outcome::Page {
            status, cacheable, ..
        } = out
        else {
            panic!("{path} redirected");
        };
        assert!(!cacheable, "{path}");
        assert_eq!(
            super::cache_policy(status, cacheable),
            (false, "no-store"),
            "{path}: no ETag, no edge copy"
        );
    }
    // The same page from a healthy store may be cached.
    let Outcome::Page { cacheable, .. } =
        run(render(SampleSource::get(), &Db(&db), &Db(&db), "/", "")).unwrap()
    else {
        panic!("redirect");
    };
    assert!(cacheable);
    assert!(super::cache_policy(200, true).0);
    assert!(!super::cache_policy(404, true).0, "404s are never stored");
}

#[test]
fn a_preview_is_the_post_page_with_the_site_theme_and_options() {
    let db = MemoryStore::default();
    put(
        &db,
        "accent",
        "{\"light\":\"#123456\",\"dark\":\"#abcdef\"}",
    );
    let md = "## Ch\u{1b0}\u{1a1}ng m\u{1ed9}t\n\nC\u{f3} $x^2$ v\u{e0} <b>raw</b>.\n\n```rust\nfn main() {}\n```\n";
    let html = run(super::preview(
        SampleSource::get(),
        &Db(&db),
        draft("B\u{e0}i <th\u{1ed1}ng>", md, ""),
    ))
    .unwrap();
    assert!(html.contains("<html lang=\"vi\""), "the draft's language");
    assert!(
        html.contains("B\u{e0}i &lt;th\u{1ed1}ng&gt;"),
        "the title is escaped"
    );
    assert!(html.contains("<math"), "math is MathML, as when published");
    assert!(
        html.contains("data-lang=\"rust\""),
        "code keeps its language for the highlighter"
    );
    assert!(!html.contains("<b>"), "raw HTML in Markdown is dropped");
    assert!(
        html.contains("light-dark(#123456,#abcdef)"),
        "stored theme options apply"
    );
    assert!(
        !html.to_ascii_lowercase().contains("<script"),
        "the preview frame runs no theme code"
    );
    assert!(
        html.contains("</html>"),
        "nothing after the last script is lost"
    );
}

fn draft(title: &str, markdown: &str, excerpt: &str) -> super::Draft {
    super::Draft {
        title: title.to_owned(),
        markdown: markdown.to_owned(),
        lang: "vi".to_owned(),
        excerpt: excerpt.to_owned(),
        slug: String::new(),
        is_page: false,
        published_at: 0,
        tags: Vec::new(),
        cover: None,
        series: None,
        author: None,
    }
}

#[test]
fn a_preview_shows_the_post_settings_as_the_post_page_does() {
    let db = MemoryStore::default();
    let mut d = draft("T", "First paragraph with $x^2$.\n\nSecond.\n", "");
    d.tags = vec![super::source::Tag {
        id: plumblog_model::TagId(3),
        slug: "rivers".to_owned(),
        name: "Rivers".to_owned(),
    }];
    d.series = Some(super::source::PostSeries {
        slug: "autumn".to_owned(),
        title: "Autumn walks".to_owned(),
        position: Some(2),
    });
    d.author = Some(super::source::PostAuthor {
        slug: "wren".to_owned(),
        name: "Wren Owner".to_owned(),
    });
    d.published_at = 1_700_000_000;
    let html = run(super::preview(SampleSource::get(), &Db(&db), d)).unwrap();
    assert!(html.contains(super::PREVIEW_MARK), "marked for the editor");
    assert!(
        html.contains("<head>") && html.find(super::PREVIEW_MARK) > html.find("<head>"),
        "the mark is inside the head"
    );
    assert!(
        html.contains("Rivers") && html.contains("/tag/rivers"),
        "tags"
    );
    assert!(
        html.contains("Autumn walks") && html.contains("(2)"),
        "series and position"
    );
    assert!(html.contains("Wren Owner"), "author byline");
    assert!(html.contains("2023-11-14"), "the post's own date");
    // No excerpt written: the automatic one, math written as it reads, as the published page.
    assert!(
        html.contains("First paragraph with x\u{b2}. Second."),
        "automatic excerpt"
    );
    let written = run(super::preview(
        SampleSource::get(),
        &Db(&db),
        draft("T", "Body.\n", "Written by hand."),
    ))
    .unwrap();
    assert!(
        written.contains("Written by hand."),
        "a written excerpt replaces it"
    );
}

/// Counts the store reads `configured` makes (each `ExtSource` call is one D1 statement).
struct Counting<'a>(Db<'a, MemoryStore>, std::cell::Cell<u32>);

impl ExtSource for Counting<'_> {
    async fn content_version(&self) -> Result<u64, String> {
        self.1.set(self.1.get() + 1);
        self.0.content_version().await
    }
    async fn render_options(
        &self,
        theme: &str,
        bundled: &[&str],
    ) -> Result<plumblog_store::RenderOptions, String> {
        self.1.set(self.1.get() + 1);
        self.0.render_options(theme, bundled).await
    }
    async fn comments(
        &self,
        post: &super::source::StoredPost,
        lang: &str,
    ) -> Result<Option<plumblog_render::Comments>, String> {
        self.1.set(self.1.get() + 1);
        self.0.comments(post, lang).await
    }
}

/// The smallest plugin with an option, as `build.rs` embeds one (TOML already converted to JSON).
const TINY: &[(&str, &str)] = &[
    (
        "plugin.toml.json",
        r#"{"name":"tiny","version":"0.1.0","slots":["footer"],"options":{"greeting":{"type":"short_text","label":"options.greeting","default":"Hi","max_len":40}}}"#,
    ),
    (
        "locales/en.toml.json",
        r#"{"options":{"greeting":"Greeting"}}"#,
    ),
    (
        "partials/footer.html",
        "<p class=\"tiny\">{{ plugin.options.greeting }}</p>",
    ),
];

/// [`TINY`] under another name, so a theme can bundle two.
const TINY2: &[(&str, &str)] = &[
    (
        "plugin.toml.json",
        r#"{"name":"tiny2","version":"0.1.0","slots":["footer"],"options":{"greeting":{"type":"short_text","label":"options.greeting","default":"Hi","max_len":40}}}"#,
    ),
    (
        "locales/en.toml.json",
        r#"{"options":{"greeting":"Greeting"}}"#,
    ),
    (
        "partials/footer.html",
        "<p class=\"tiny2\">{{ plugin.options.greeting }}</p>",
    ),
];

fn load_theme(
    plugins: &[(&str, &'static [(&'static str, &'static str)])],
) -> plumblog_render::Theme {
    let plugins = plugins
        .iter()
        .map(|(name, files)| plumblog_render::Plugin::load(name, files, "/plugin/x").unwrap())
        .collect();
    plumblog_render::Theme::load(
        &super::source::THEME_FILES,
        None,
        plugins,
        super::THEME_ASSETS_URL,
    )
    .unwrap()
}

/// `configured` over a store holding these plugins `(id, enabled, stored greeting JSON)`:
/// the store reads it made and the theme's own problems.
fn configured_reads(
    theme: &plumblog_render::Theme,
    plugins: &[(&str, bool, Option<&str>)],
) -> (u32, Vec<String>) {
    let db = MemoryStore::default();
    for (id, enabled, greeting) in plugins {
        run(db.put_plugin(plumblog_store::PluginState {
            id: (*id).into(),
            enabled: *enabled,
            disabled_reason: None,
            updated_at: 1,
        }))
        .unwrap();
        if let Some(g) = greeting {
            run(db.put_option(OptionOwner::Plugin, id, "greeting", g, 2)).unwrap();
        }
    }
    let c = Counting(Db(&db), std::cell::Cell::new(0));
    let (_, complete) = run(super::configured(theme, &c)).unwrap();
    assert!(complete);
    // The log lines `configured` prints: the same call `configured` makes.
    let (stored, enabled) = run(db.render_options(theme.name(), &theme.plugin_names())).unwrap();
    let (_, problems) = theme.with_options(&stored, &enabled);
    (c.1.get(), problems)
}

/// A bundled plugin, on or off, adds no store read to a page: the cron's subrequest budget
/// and every cache miss pay the same as with no plugin at all. This counts `ExtSource` calls;
/// that the call is one D1 statement is held by the D1-only contract case
/// `d1_render_options_is_one_statement` (crates/worker/src/d1/selftest.rs), which counts
/// statements on real D1 for any number of bundled plugins.
#[test]
fn a_bundled_plugin_adds_no_store_read() {
    let none = load_theme(&[]);
    let bundled = load_theme(&[("tiny", TINY)]);
    assert!(!bundled.plugin_names().is_empty(), "tiny is bundled");
    let base = configured_reads(&none, &[]).0;
    assert_eq!(base, 1);
    assert_eq!(
        configured_reads(&bundled, &[]).0,
        base,
        "bundled, never switched"
    );
    assert_eq!(
        configured_reads(&bundled, &[("tiny", false, Some("\"Hi\""))]).0,
        base,
        "bundled, disabled"
    );
    assert_eq!(
        configured_reads(&bundled, &[("tiny", true, Some("\"Hi\""))]).0,
        base,
        "bundled, enabled"
    );
}

#[test]
fn several_enabled_plugins_add_no_store_read() {
    let two = load_theme(&[("tiny", TINY), ("tiny2", TINY2)]);
    assert_eq!(two.plugin_names().len(), 2);
    let (reads, problems) = configured_reads(
        &two,
        &[
            ("tiny", true, Some("\"A\"")),
            ("tiny2", true, Some("\"B\"")),
            ("gone", true, Some("\"C\"")),
        ],
    );
    assert_eq!(reads, 1, "two enabled plugins, one read");
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn an_invalid_stored_plugin_option_logs_and_keeps_the_default() {
    let bundled = load_theme(&[("tiny", TINY)]);
    // Longer than max_len 40.
    let (reads, problems) = configured_reads(
        &bundled,
        &[("tiny", true, Some(&format!("\"{}\"", "x".repeat(60))))],
    );
    assert_eq!(reads, 1);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("option.invalid owner=plugin:tiny key=greeting"),
        "{problems:?}"
    );
    assert!(problems[0].ends_with("using the default"), "{problems:?}");
}

/// The same three states as pages: the beacon is on the page only when `stats` is enabled,
/// and its stored option reaches the script.
#[test]
fn the_beacon_follows_the_enabled_state_and_its_option() {
    let beacon = "<script>(function(R){";
    let db = MemoryStore::default();
    assert!(!page(&db, "/").contains(beacon), "bundled, never switched");
    let plugin = |enabled| plumblog_store::PluginState {
        id: "stats".into(),
        enabled,
        disabled_reason: None,
        updated_at: 1,
    };
    run(db.put_plugin(plugin(false))).unwrap();
    assert!(!page(&db, "/").contains(beacon), "disabled");
    run(db.put_plugin(plugin(true))).unwrap();
    let on = page(&db, "/");
    assert_eq!(on.matches(beacon).count(), 1);
    assert!(on.contains("})(1)</script>"), "respect_dnt defaults to on");
    run(db.put_option(OptionOwner::Plugin, "stats", "respect_dnt", "false", 2)).unwrap();
    assert!(page(&db, "/").contains("})(0)</script>"), "option applied");
}

/// plugin.toml `requires = ["STATS"]`: without that Worker binding the enabled plugin is not
/// active, so no beacon; with it, the beacon is back.
#[test]
fn a_plugin_missing_a_required_binding_renders_nothing() {
    let beacon = "<script>(function(R){";
    let db = MemoryStore::default();
    run(db.put_plugin(plumblog_store::PluginState {
        id: "stats".into(),
        enabled: true,
        disabled_reason: None,
        updated_at: 1,
    }))
    .unwrap();
    crate::theme_runtime::set_absent(&["STATS"]);
    let without = page(&db, "/");
    crate::theme_runtime::set_absent(&[]);
    assert!(!without.contains(beacon), "no STATS binding: no beacon");
    assert_eq!(
        crate::theme_runtime::missing(&["STATS".into()]),
        Vec::<String>::new()
    );
    assert_eq!(page(&db, "/").matches(beacon).count(), 1, "bound: beacon");
}
