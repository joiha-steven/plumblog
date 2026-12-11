use super::db::Db;
use super::routes::{Route, parse};
use super::sample::SampleSource;
use super::source::{
    AuthorInfo, Filter, IndexEntry, IndexPresence, Neighbours, ReaderSource, SeriesInfo, Settings,
    SitemapPost, Slice, StoredPost, Tag, TaxonPage, YearCount,
};
use super::{Outcome, render};
use plumblog_model::zone::Zone;
use plumblog_model::{Result, TagId};
use plumblog_store::memory::MemoryStore;
use plumblog_store::{Redirect, RedirectHit};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// The sample source never awaits, so one poll finishes; no executor dependency for tests.
pub(crate) fn run<F: Future>(f: F) -> F::Output {
    match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("sample source future was pending"),
    }
}

fn get(path: &str) -> (u16, String) {
    match run(render(
        SampleSource::get(),
        &Db(&MemoryStore::default()),
        &Db(&MemoryStore::default()),
        path,
        "",
    ))
    .unwrap()
    {
        Outcome::Page { status, body, .. } => (status, body),
        Outcome::Redirect(to) | Outcome::Stored(to) => (301, to),
        Outcome::TempRedirect(to) | Outcome::ExternalRedirect(to) => (302, to),
    }
}

pub(super) fn get_typed(path: &str) -> (u16, &'static str, String) {
    get_from(SampleSource::get(), path)
}

pub(super) fn get_from(src: &impl ReaderSource, path: &str) -> (u16, &'static str, String) {
    let db = MemoryStore::default();
    match run(render(src, &Db(&db), &Db(&db), path, "")).unwrap() {
        Outcome::Page {
            status,
            content_type,
            body,
            ..
        } => (status, content_type, body),
        Outcome::Redirect(to)
        | Outcome::Stored(to)
        | Outcome::TempRedirect(to)
        | Outcome::ExternalRedirect(to) => {
            panic!("{path} redirected to {to}")
        }
    }
}

/// The sample posts with changes: other languages, hostile titles, a configured origin.
pub(super) struct Fixture {
    posts: SampleSource,
    settings: Settings,
    /// Store reads the page made, `settings` and its date excluded: those are counted by the
    /// prerender's per-page base, the rest by its per-route constant.
    pub(super) reads: std::cell::Cell<u32>,
    /// Main menu reads (`menu_tags`, `menu_pages`), counted apart: only a page that prints the
    /// menu asks.
    pub(super) menu_reads: std::cell::Cell<u32>,
}

impl Fixture {
    pub(super) fn new(edit: impl FnOnce(&mut Vec<StoredPost>, &mut Settings)) -> Self {
        let sample = SampleSource::get();
        let mut posts = sample.all_posts().to_vec();
        let mut settings = run(sample.settings()).unwrap();
        // The sample's own translated pair is covered by the worker tests; these fixtures
        // build their own languages from a single-language site.
        posts.retain(|p| p.lang == settings.lang);
        for p in &mut posts {
            p.translations.clear();
        }
        edit(&mut posts, &mut settings);
        let posts = SampleSource::from_posts(posts);
        Self {
            posts,
            settings,
            reads: std::cell::Cell::new(0),
            menu_reads: std::cell::Cell::new(0),
        }
    }
}

impl ReaderSource for Fixture {
    fn menu_tags(
        &self,
        _lang: &str,
        _ids: &[TagId],
        _reps: bool,
    ) -> impl Future<Output = Result<Vec<Tag>>> {
        self.menu_reads.set(self.menu_reads.get() + 1);
        std::future::ready(Ok(Vec::new()))
    }
    fn menu_pages(
        &self,
        _ids: &[plumblog_model::PostId],
    ) -> impl Future<Output = Result<Vec<(plumblog_model::PostId, super::menu::PageLink)>>> {
        self.menu_reads.set(self.menu_reads.get() + 1);
        std::future::ready(Ok(Vec::new()))
    }
    async fn settings_updated(&self) -> Result<Option<i64>> {
        self.posts.settings_updated().await
    }
    fn settings(&self) -> impl Future<Output = Result<Settings>> {
        std::future::ready(Ok(self.settings.clone()))
    }
    async fn posts(&self, filter: Filter<'_>, offset: usize, limit: usize) -> Result<Slice> {
        self.reads.set(self.reads.get() + 1);
        self.posts.posts(filter, offset, limit).await
    }
    async fn post(&self, lang: &str, slug: &str) -> Result<Option<Neighbours>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.post(lang, slug).await
    }
    async fn post_rep(&self, main: &str, slug: &str, versions: bool) -> Result<Option<Neighbours>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.post_rep(main, slug, versions).await
    }
    async fn post_away(&self, main: &str, lang: &str, slug: &str) -> Result<Option<Neighbours>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.post_away(main, lang, slug).await
    }
    async fn rep_link(
        &self,
        main: &str,
        lang: &str,
        slug: &str,
    ) -> Result<Option<(String, String)>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.rep_link(main, lang, slug).await
    }
    async fn feed_reps(&self, main: &str, limit: usize) -> Result<Vec<StoredPost>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.feed_reps(main, limit).await
    }
    async fn versions(&self, posts: &mut [StoredPost]) -> Result<()> {
        self.reads.set(self.reads.get() + 1);
        self.posts.versions(posts).await
    }
    async fn feed(&self, lang: &str, limit: usize) -> Result<Vec<StoredPost>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.feed(lang, limit).await
    }
    async fn sitemap_posts(&self, limit: usize) -> Result<Vec<SitemapPost>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.sitemap_posts(limit).await
    }
    async fn tag(&self, slug: &str) -> Result<Option<Tag>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.tag(slug).await
    }
    async fn series(&self, slug: &str) -> Result<Option<SeriesInfo>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.series(slug).await
    }
    async fn author(&self, slug: &str) -> Result<Option<AuthorInfo>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.author(slug).await
    }
    async fn author_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.author_pages(langs, reps).await
    }
    async fn author_langs(&self, author: &AuthorInfo, langs: &[String]) -> Result<Vec<String>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.author_langs(author, langs).await
    }
    async fn tag_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.tag_pages(langs, reps).await
    }
    async fn series_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.series_pages(langs, reps).await
    }
    async fn tag_langs(&self, tag: &Tag, langs: &[String]) -> Result<Vec<String>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.tag_langs(tag, langs).await
    }
    async fn series_langs(&self, series: &SeriesInfo, langs: &[String]) -> Result<Vec<String>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.series_langs(series, langs).await
    }
    async fn years(&self, reps: Option<&str>, zone: Zone) -> Result<Vec<i32>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.years(reps, zone).await
    }
    async fn tag_index(&self, lang: &str, limit: usize, reps: bool) -> Result<Vec<IndexEntry>> {
        self.posts.tag_index(lang, limit, reps).await
    }
    async fn series_index(&self, lang: &str, limit: usize, reps: bool) -> Result<Vec<IndexEntry>> {
        self.posts.series_index(lang, limit, reps).await
    }
    async fn year_counts(&self, reps: Option<&str>, zone: Zone) -> Result<Vec<YearCount>> {
        self.posts.year_counts(reps, zone).await
    }
    async fn year_counts_native(&self, lang: &str, zone: Zone) -> Result<Vec<YearCount>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.year_counts_native(lang, zone).await
    }
    async fn index_presence(&self, langs: &[String]) -> Result<Vec<IndexPresence>> {
        self.posts.index_presence(langs).await
    }
    async fn post_exists(&self, lang: &str, slug: &str) -> Result<bool> {
        self.reads.set(self.reads.get() + 1);
        self.posts.post_exists(lang, slug).await
    }
    async fn langs_with_posts(&self, langs: &[String]) -> Result<Vec<String>> {
        self.reads.set(self.reads.get() + 1);
        self.posts.langs_with_posts(langs).await
    }
    async fn redirect(&self, path: &str, lang: &str) -> Result<Option<RedirectHit>> {
        self.posts.redirect(path, lang).await
    }
    async fn folder_redirect(&self, folders: &[&str]) -> Result<Option<Redirect>> {
        self.posts.folder_redirect(folders).await
    }
}

/// Every first path segment the Worker or its assets answer is never a post.
#[test]
fn router_owned_segments_are_not_posts() {
    for owned in [
        "page", "tag", "archive", "search", "theme", "plugin", "media", "admin", "api", "healthz",
    ] {
        assert!(
            !matches!(parse(&format!("/{owned}")), Route::Post { .. }),
            "/{owned}"
        );
        assert!(super::routes::RESERVED.contains(&owned), "{owned}");
    }
    // `series` is reserved for new posts. `/series` is the series index, but the page serves
    // a post stored with that slug before the index existed (taxon_tests).
    assert!(super::routes::RESERVED.contains(&"series"));
    assert_eq!(
        parse("/series"),
        Route::TaxonIndex {
            kind: super::routes::Taxon::Series,
            lang: None
        }
    );
}

#[test]
fn taxon_routes() {
    let tag = |lang: Option<&str>, page| Route::Tag {
        lang: lang.map(Into::into),
        slug: "rust".into(),
        page,
    };
    let series = |lang: Option<&str>, page| Route::Series {
        lang: lang.map(Into::into),
        slug: "rust".into(),
        page,
    };
    assert_eq!(parse("/tag/rust"), tag(None, 1));
    assert_eq!(parse("/vi/tag/rust"), tag(Some("vi"), 1));
    assert_eq!(parse("/vi/tag/rust/page/2"), tag(Some("vi"), 2));
    assert_eq!(parse("/series/rust"), series(None, 1));
    assert_eq!(parse("/series/rust/page/4"), series(None, 4));
    assert_eq!(parse("/pt-br/series/rust"), series(Some("pt-br"), 1));
    assert_eq!(
        parse("/series/rust/page/1"),
        Route::Redirect("/series/rust".into())
    );
    assert_eq!(
        parse("/vi/series/rust/page/1"),
        Route::TaxonFirstPage {
            kind: super::routes::Taxon::Series,
            lang: "vi".into(),
            slug: "rust".into()
        }
    );
    let author = |lang: Option<&str>, page| Route::Author {
        lang: lang.map(Into::into),
        slug: "mai".into(),
        page,
    };
    assert_eq!(parse("/author/mai"), author(None, 1));
    assert_eq!(parse("/vi/author/mai/page/3"), author(Some("vi"), 3));
    assert_eq!(
        parse("/author/mai/page/1"),
        Route::Redirect("/author/mai".into())
    );
    assert_eq!(
        parse("/vi/author/mai/page/1"),
        Route::TaxonFirstPage {
            kind: super::routes::Taxon::Author,
            lang: "vi".into(),
            slug: "mai".into()
        }
    );
    // Like `/series`, `/author` alone stays a post path for a post stored before the pages.
    assert!(super::routes::RESERVED.contains(&"author"));
    assert_eq!(
        parse("/author"),
        Route::Post {
            lang: None,
            slug: "author".into()
        }
    );
    for bad in [
        "/author/Mai",
        "/author/mai/page/0",
        "/author/mai/extra",
        "/vi/author",
        "/author/author/mai",
    ] {
        assert!(!matches!(parse(bad), Route::Author { .. }), "{bad}");
    }
    for bad in [
        "/series",
        "/vi/tag",
        "/tag/Rust",
        "/tag/rust/page",
        "/tag/rust/page/0",
        "/tag/rust/extra",
        "/vi/series/rust/page/02",
        "/api/tag/rust",
        "/tag/tag/rust",
    ] {
        assert!(
            !matches!(parse(bad), Route::Tag { .. } | Route::Series { .. }),
            "{bad}"
        );
    }
}

#[test]
fn language_home_routes() {
    let lh = |lang: &str, page| Route::LangHome {
        lang: lang.into(),
        page,
    };
    assert_eq!(parse("/vi/"), lh("vi", 1));
    assert_eq!(parse("/pt-br/"), lh("pt-br", 1));
    assert_eq!(parse("/vi/page/2"), lh("vi", 2));
    assert_eq!(
        parse("/vi/page/1"),
        Route::LangFirstPage { lang: "vi".into() }
    );
    assert_eq!(parse("/vi/page/02"), Route::NotFound);
    assert_eq!(parse("/vi/page/2/"), Route::Redirect("/vi/page/2".into()));
    // Not languages: reserved words, slugs, other shapes.
    assert_eq!(parse("/api/"), Route::Redirect("/api".into()));
    assert_eq!(
        parse("/hello-world/"),
        Route::Redirect("/hello-world".into())
    );
    assert_eq!(parse("/tag/page/2"), Route::NotFound);
    // A language's tag page is a route (whether the language is listed is the page's call).
    assert_eq!(
        parse("/vi/tag/x"),
        Route::Tag {
            lang: Some("vi".into()),
            slug: "x".into(),
            page: 1
        }
    );
    // `/vi` stays a post slug.
    assert_eq!(
        parse("/vi"),
        Route::Post {
            lang: None,
            slug: "vi".into()
        }
    );
}

#[test]
fn search_routes() {
    assert_eq!(parse("/search"), Route::Search { lang: None });
    assert_eq!(
        parse("/vi/search"),
        Route::Search {
            lang: Some("vi".into())
        }
    );
    assert_eq!(parse("/vi/search/"), Route::Redirect("/vi/search".into()));
    // Reserved first segments are not languages.
    assert_eq!(parse("/api/search"), Route::NotFound);
    assert_eq!(parse("/vi/search/x"), Route::NotFound);
}

#[test]
fn routes_parse_to_one_canonical_url() {
    assert_eq!(parse("/"), Route::Home { page: 1 });
    assert_eq!(parse("/page/2"), Route::Home { page: 2 });
    assert_eq!(parse("/page/1"), Route::Redirect("/".into()));
    assert_eq!(parse("/page/02"), Route::NotFound);
    assert_eq!(parse("/page/x"), Route::NotFound);
    assert_eq!(
        parse("/hello-world/"),
        Route::Redirect("/hello-world".into())
    );
    assert_eq!(
        parse("/hello-world"),
        Route::Post {
            lang: None,
            slug: "hello-world".into()
        }
    );
    assert_eq!(parse("/Hello"), Route::NotFound);
    assert_eq!(
        parse("/tag"),
        Route::TaxonIndex {
            kind: super::routes::Taxon::Tag,
            lang: None
        }
    );
    assert_eq!(parse("/archive"), Route::ArchiveIndex { lang: None });
    assert_eq!(parse("/tag/"), Route::Redirect("/tag".into()));
    assert_eq!(parse("/vi/series/"), Route::Redirect("/vi/series".into()));
    assert_eq!(
        parse("/vi/tag"),
        Route::TaxonIndex {
            kind: super::routes::Taxon::Tag,
            lang: Some("vi".into())
        }
    );
    // The archive is per language while `multilang` is by_lang (`/<lang>/archive`).
    assert_eq!(
        parse("/vi/archive"),
        Route::ArchiveIndex {
            lang: Some("vi".into())
        }
    );
    assert_eq!(
        parse("/vi/archive/2026/page/2"),
        Route::Archive {
            lang: Some("vi".into()),
            year: 2026,
            page: 2
        }
    );
    assert_eq!(
        parse("/vi/archive/2026/page/1"),
        Route::ArchiveFirstPage {
            lang: Some("vi".into()),
            year: 2026
        }
    );
    assert_eq!(parse("/archive/"), Route::Redirect("/archive".into()));
    assert_eq!(
        parse("/tag/rust"),
        Route::Tag {
            lang: None,
            slug: "rust".into(),
            page: 1
        }
    );
    assert_eq!(
        parse("/tag/rust/page/3"),
        Route::Tag {
            lang: None,
            slug: "rust".into(),
            page: 3
        }
    );
    assert_eq!(
        parse("/tag/rust/page/1"),
        Route::Redirect("/tag/rust".into())
    );
    assert_eq!(
        parse("/archive/2026"),
        Route::Archive {
            lang: None,
            year: 2026,
            page: 1
        }
    );
    assert_eq!(
        parse("/archive/2026/page/2"),
        Route::Archive {
            lang: None,
            year: 2026,
            page: 2
        }
    );
    assert_eq!(
        parse("/archive/2026/page/1"),
        Route::Redirect("/archive/2026".into())
    );
    assert_eq!(parse("/archive/26"), Route::NotFound);
    assert_eq!(parse("/a/b"), Route::NotFound);
}

/// Request paths that once became off-site or self-looping redirects (review of #29).
#[test]
fn hostile_paths_never_redirect_off_site_or_to_themselves() {
    for path in [
        "//evil.com/",
        "//evil.com",
        "/\\evil.com/",
        "//",
        "///",
        "/%2F%2Fevil.com/",
        "/%2f%2fevil.com/",
        "/%5Cevil.com/",
        "/post//",
        "/tag//rust/",
    ] {
        assert_eq!(parse(path), Route::NotFound, "{path}");
    }
    // Every redirect the router does produce is a same-site absolute path.
    for path in ["/post/", "/page/1", "/tag/rust/page/1", "/archive/2026/"] {
        match parse(path) {
            Route::Redirect(to) => assert!(
                to.starts_with('/') && !to.starts_with("//") && to != path,
                "{path} -> {to}"
            ),
            other => panic!("{path}: {other:?}"),
        }
    }
}

#[test]
fn home_pages_list_pinned_first_and_link_older() {
    let (status, html) = get("/");
    assert_eq!(status, 200);
    assert!(html.contains("<title>Plum Notes</title>"));
    let pinned = html.find("Why I keep my tools small").unwrap();
    let newest = html.find("Reading on screens, done properly").unwrap();
    assert!(pinned < newest, "pinned post comes first");
    assert!(html.contains("href=\"/page/2\" rel=\"next\""));
    assert!(!html.contains("First post"), "page 1 holds per_page posts");

    let (status, html) = get("/page/2");
    assert_eq!(status, 200);
    assert!(html.contains("First post"));
    assert!(html.contains("href=\"/\" rel=\"prev\""));
    assert!(!html.contains("rel=\"next\">"));

    assert_eq!(get("/page/9").0, 404);
    assert_eq!(get("/page/1"), (301, "/".into()));
}

#[test]
fn post_page_has_content_neighbours_and_tags() {
    let (status, html) = get("/reading-on-screens");
    assert_eq!(status, 200);
    assert!(html.contains("<title>Reading on screens, done properly - Plum Notes</title>"));
    assert!(
        html.contains("<link rel=\"canonical\" href=\"https://blog.test/reading-on-screens\">")
    );
    assert!(
        html.contains("<section class=\"footnotes\""),
        "stored HTML is inserted as is"
    );
    assert!(html.contains("Oct 2, 2026"));
    assert!(html.contains("href=\"/tag/typography\" rel=\"tag\""));
    // Older post is "previous", newer is "next".
    assert!(html.contains("class=\"prev\" href=\"/a-tiny-http-server\""));
    assert!(html.contains("class=\"next\" href=\"/why-small-tools\""));
    assert_eq!(get("/no-such-post").0, 404);
}

#[test]
fn sample_posts_go_through_the_markdown_renderer() {
    let (status, html) = get("/a-tiny-http-server");
    assert_eq!(status, 200);
    // A block of 3+ lines carries its digit count and one span per line (line numbers).
    assert!(html.contains("<div class=\"code\" data-lang=\"rust\" data-digits=\""));
    assert!(html.contains("<span class=\"ln\">"));
    assert!(
        html.contains("1 min read"),
        "reading time comes from Rendered"
    );
}

#[test]
fn tag_and_archive_pages() {
    let (status, html) = get("/tag/tools");
    assert_eq!(status, 200);
    assert!(html.contains("<h1 class=\"list-title\">#tools</h1>"));
    assert!(html.contains("Notes in plain text"));
    assert!(!html.contains("Slow mornings"), "only posts with the tag");
    assert_eq!(get("/tag/nope").0, 404);

    let (status, html) = get("/archive/2025");
    assert_eq!(status, 200);
    assert!(html.contains("Posts from 2025"));
    assert!(html.contains("Static sites, revisited"));
    assert!(!html.contains("Slow mornings"));
    assert!(html.contains("href=\"/archive/2026\""));
    assert_eq!(get("/archive/1999").0, 404);
    // Paged like home: 2026 has six sample posts, five per page.
    let (status, html) = get("/archive/2026");
    assert_eq!(status, 200);
    assert!(html.contains("href=\"/archive/2026/page/2\" rel=\"next\">"));
    assert!(!html.contains("Slow mornings"));
    let (status, html) = get("/archive/2026/page/2");
    assert_eq!(status, 200);
    assert!(html.contains("Slow mornings"));
    assert!(html.contains("href=\"/archive/2026\" rel=\"prev\">"));
    assert_eq!(get("/archive/2026/page/3").0, 404);
    assert_eq!(get("/archive/2026/page/1"), (301, "/archive/2026".into()));
}

#[test]
fn not_found_is_friendly_and_suggests_posts() {
    let (status, html) = get("/a/b/c");
    assert_eq!(status, 404);
    assert!(html.contains("Page not found"));
    assert!(html.contains("noindex"));
    assert!(
        html.contains("Why I keep my tools small"),
        "suggests recent posts"
    );
}

/// "Recent posts" on the 404 page means newest by date: a pinned post leads the home page, but an
/// old one is not recent (spring audit 2026-12-09, S7).
#[test]
fn not_found_suggests_the_newest_posts_not_the_pinned_one_first() {
    let mut posts = SampleSource::get().all_posts().to_vec();
    let pinned = posts.iter_mut().find(|p| p.pinned).unwrap();
    pinned.published_at = super::sample::unix_from_date("2020-01-01");
    let title = pinned.title.clone();
    let src = SampleSource::from_posts(posts);
    let (status, _, html) = get_from(&src, "/a/b/c");
    assert_eq!(status, 404);
    let recent = &html[html.find("class=\"list-sub\"").unwrap()..];
    assert!(
        !recent.contains(title.as_str()),
        "a 2020 post is not recent: {recent}"
    );
    let dates: Vec<&str> = recent
        .split("<time datetime=\"")
        .skip(1)
        .map(|t| &t[..10])
        .collect();
    assert_eq!(dates.len(), 5, "{dates:?}");
    assert!(
        dates.windows(2).all(|w| w[0] >= w[1]),
        "newest first: {dates:?}"
    );
}

#[test]
fn every_page_renders_without_a_blowup() {
    // Wall time on a shared CI runner is a poor clock, and a debug build on the host says
    // little about wasm, so this gates only on a ratio to a reference workload (a serial hash
    // of a fixed buffer, same build profile) timed in the same loop, so a slow machine slows
    // both. Measured normal ratio: see the `ratio` in the `perf` line (1.0-1.9 per page, debug
    // build, laptop); K = 8 is about 4x that, so a uniform 10x slowdown fails. It catches a slowdown, not the budget. The real
    // per-page time is the `perf` line (`scripts/perf` shows it; PLUMBLOG_PERF_STRICT holds it
    // to 2 ms natively) and the Worker's Server-Timing.
    const K: f64 = 8.0;
    let buf = vec![0x5a_u8; 64 * 1024];
    let reference = || {
        let t = std::time::Instant::now();
        let h = std::hint::black_box(&buf)
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
        std::hint::black_box(h);
        t.elapsed()
    };
    for path in [
        "/",
        "/reading-on-screens",
        "/tag/tools",
        "/archive/2026",
        "/x/y",
    ] {
        get(path);
        // Interleaved single renders, minimum per side: a window much longer than the reference
        // would catch scheduler time slices that the reference escapes.
        let (mut per, mut calibration) = (std::time::Duration::MAX, std::time::Duration::MAX);
        for _ in 0..100 {
            let start = std::time::Instant::now();
            get(path);
            per = per.min(start.elapsed());
            calibration = calibration.min(reference());
        }
        eprintln!(
            "perf page render {path}: {per:?} (budget 2ms natively); reference {calibration:?}, ratio {:.2} (limit {K})",
            per.as_secs_f64() / calibration.as_secs_f64()
        );
        if std::env::var_os("PLUMBLOG_PERF_STRICT").is_some() {
            assert!(per.as_micros() < 2_000, "{path} took {per:?} natively");
        }
        assert!(
            per.as_secs_f64() < K * calibration.as_secs_f64(),
            "{path} took {per:?}, reference {calibration:?}: over {K}x"
        );
    }
}

/// List pages with the spring option `list_images` on and a cover on every post (two formats,
/// four widths each): each row then prints a `<picture>`. Timed against the same pages with the
/// option off, interleaved; the `perf` lines are what `scripts/perf` shows, and the gate is the
/// same ratio to a reference workload as `every_page_renders_without_a_blowup`.
#[test]
fn every_page_renders_list_images() {
    use plumblog_render::{Image, ImageSource};
    use plumblog_store::{OptionOwner, SettingsStore};
    const K: f64 = 8.0;
    const ROUNDS: u32 = 5;
    let srcset = |ext: &str| {
        [480, 960, 1440, 1920]
            .iter()
            .map(|w| format!("/media/7/cover-{w}-0123456789abcdef.{ext} {w}w"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let cover = Image {
        src: "/media/7/cover-1440-0123456789abcdef.webp".into(),
        srcset: None,
        width: 1440,
        height: 960,
        alt: "A cover".into(),
        sources: vec![
            ImageSource {
                mime: "image/avif".into(),
                srcset: srcset("avif"),
            },
            ImageSource {
                mime: "image/webp".into(),
                srcset: srcset("webp"),
            },
        ],
    };
    let fixture = Fixture::new(|posts, _| {
        for p in posts.iter_mut() {
            p.cover = Some(cover.clone());
        }
    });
    let (off, on) = (MemoryStore::default(), MemoryStore::default());
    run(on.put_option(OptionOwner::Theme, "spring", "list_images", "true", 1)).unwrap();
    let html =
        |db: &MemoryStore, path: &str| match run(render(&fixture, &Db(db), &Db(db), path, ""))
            .unwrap()
        {
            Outcome::Page { body, .. } => body,
            _ => panic!("{path} did not render a page"),
        };
    let buf = vec![0x5a_u8; 64 * 1024];
    let reference = || {
        let t = std::time::Instant::now();
        let h = std::hint::black_box(&buf)
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
        std::hint::black_box(h);
        t.elapsed()
    };
    for path in ["/", "/tag/tools", "/archive/2026"] {
        assert!(
            html(&on, path).contains("<span class=\"thumb\"><picture>"),
            "{path}"
        );
        assert!(!html(&off, path).contains("class=\"thumb\""), "{path}");
        let (mut with, mut without, mut calibration) = (
            std::time::Duration::MAX,
            std::time::Duration::MAX,
            std::time::Duration::MAX,
        );
        // Best of up to ROUNDS x 100 interleaved runs, with the minimums kept across rounds: a
        // busy machine inflates a whole burst of runs, but a real blowup (per-image or
        // quadratic) stays over K in every round. Stop at the first round that passes.
        for round in 0..ROUNDS {
            for _ in 0..100 {
                let t = std::time::Instant::now();
                html(&on, path);
                with = with.min(t.elapsed());
                let t = std::time::Instant::now();
                html(&off, path);
                without = without.min(t.elapsed());
                calibration = calibration.min(reference());
            }
            if with.as_secs_f64() < K * calibration.as_secs_f64() {
                break;
            }
            if round + 1 < ROUNDS {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        eprintln!(
            "perf page render {path} with list images: {with:?} (without {without:?}; budget 2ms natively); reference {calibration:?}, ratio {:.2} (limit {K})",
            with.as_secs_f64() / calibration.as_secs_f64()
        );
        if std::env::var_os("PLUMBLOG_PERF_STRICT").is_some() {
            assert!(with.as_micros() < 2_000, "{path} took {with:?} natively");
        }
        assert!(
            with.as_secs_f64() < K * calibration.as_secs_f64(),
            "{path} took {with:?}, reference {calibration:?}: over {K}x"
        );
    }
}

/// The biggest tag index a page ever lists (`INDEX_MAX` entries) renders within the same
/// budget as any page; the `perf` line is the number `scripts/perf` shows.
#[test]
fn every_page_renders_a_full_tag_index() {
    let fixture = Fixture::new(|posts, _| {
        let first = posts[0].clone();
        posts.clear();
        for i in 0..super::INDEX_MAX {
            let mut p = first.clone();
            p.slug = format!("tagged-{i}");
            p.tags = vec![Tag {
                id: plumblog_model::TagId(0),
                slug: format!("tag-{i}"),
                name: format!("Tag number {i:03}"),
            }];
            posts.push(p);
        }
    });
    let (status, _, html) = get_from(&fixture, "/tag");
    assert_eq!(status, 200);
    assert_eq!(html.matches("class=\"count\"").count(), super::INDEX_MAX);
    let mut per = std::time::Duration::MAX;
    for _ in 0..50 {
        let start = std::time::Instant::now();
        get_from(&fixture, "/tag");
        per = per.min(start.elapsed());
    }
    eprintln!(
        "perf page render /tag with {} entries: {per:?} (budget 2ms natively)",
        super::INDEX_MAX
    );
    if std::env::var_os("PLUMBLOG_PERF_STRICT").is_some() {
        assert!(per.as_micros() < 2_000, "/tag took {per:?} natively");
    }
}

/// The PNG icon check (`docs::icon_pngs`: both marks formatted and hashed) runs on every page
/// render for the `apple-touch-icon` link, so it must stay a small part of one; the `perf`
/// line is the number `scripts/perf` shows.
#[test]
fn every_page_renders_with_a_cheap_icon_check() {
    let theme = crate::theme_runtime::current().unwrap();
    let mut settings = super::reader_db::parse_settings(&[]);
    settings.title = "Plum Notes".to_owned();
    settings.icon_png = [Some("0".repeat(64)), None, None];
    let (mut check, mut page) = (std::time::Duration::MAX, std::time::Duration::MAX);
    for _ in 0..100 {
        let start = std::time::Instant::now();
        std::hint::black_box(super::docs::icon_pngs(
            &theme,
            std::hint::black_box(&settings),
        ));
        check = check.min(start.elapsed());
        let start = std::time::Instant::now();
        get("/");
        page = page.min(start.elapsed());
    }
    let share = check.as_secs_f64() / page.as_secs_f64();
    eprintln!(
        "perf icon png check per page: {check:?}, {:.1}% of the home page render ({page:?})",
        share * 100.0
    );
    // A backstop, not the budget. Measured on a laptop: 5 us, 6.5% of the home page in release
    // (scripts/perf; 0.25% of the 2 ms native page budget), 14% in a debug build, where the
    // hash is slower relative to the templates. Half the page means it grew several times.
    assert!(share < 0.5, "icon check {check:?} vs page {page:?}");
}

/// Comments stored before `0004_comment_html.sql` have no HTML: the page renders them from
/// the Markdown; newer rows use the HTML stored at submit.
#[test]
fn comment_without_stored_html_is_rendered_from_markdown() {
    use super::db::ExtSource;
    use plumblog_markdown::render_comment;
    use plumblog_store::{CommentStatus, CommentStore, NewComment, PostStore, SettingsStore};

    let db = MemoryStore::default();
    run(super::seed::sample_posts(&db)).unwrap();
    run(db.put_setting(plumblog_store::comment::SETTING_ENABLED, "true", 1)).unwrap();
    let post = run(db.find_post("en", "first-post")).unwrap().unwrap();
    let add = |body: &str, body_html: Option<&str>, at| {
        run(db.add_comment(NewComment {
            post_id: post.id,
            parent_id: None,
            author_name: "A".into(),
            body: body.into(),
            body_html: body_html.map(str::to_owned),
            status: CommentStatus::Approved,
            created_at: at,
            links: plumblog_store::CommentRefs::default(),
        }))
        .unwrap()
    };
    add("*a*", None, 1);
    add("*b*", Some("<p>stored</p>\n"), 2);
    let mut shown = run(SampleSource::get().post("en", "first-post"))
        .unwrap()
        .unwrap()
        .post;
    shown.id = post.id;
    shown.comments_enabled = true;
    let c = run(Db(&db).comments(&shown, "en", 1)).unwrap().unwrap();
    let html: Vec<&str> = c.items.iter().map(|i| i.html.as_str()).collect();
    assert_eq!(
        html,
        [render_comment("*a*").html.as_str(), "<p>stored</p>\n"]
    );
    assert_eq!(html[0], "<p><em>a</em></p>\n");
}

/// The form shows only when both switches are on and Turnstile is set up (a form that can only
/// answer "unavailable" is worse than none); off closes it but keeps what readers already saw.
#[test]
fn form_needs_the_switches_and_turnstile_and_approved_comments_stay() {
    use super::db::ExtSource;
    use plumblog_store::{CommentStatus, CommentStore, NewComment, PostStore, SettingsStore};

    let db = MemoryStore::default();
    run(super::seed::sample_posts(&db)).unwrap();
    let post = run(db.find_post("en", "first-post")).unwrap().unwrap();
    run(db.add_comment(NewComment {
        post_id: post.id,
        parent_id: None,
        author_name: "A".into(),
        body: "kept".into(),
        body_html: Some("<p>kept</p>\n".into()),
        status: CommentStatus::Approved,
        created_at: 1,
        links: plumblog_store::CommentRefs::default(),
    }))
    .unwrap();
    let mut shown = run(SampleSource::get().post("en", "first-post"))
        .unwrap()
        .unwrap()
        .post;
    shown.id = post.id;
    shown.comments_enabled = true;
    let read_post = |db: &MemoryStore, p: &_| run(Db(db).comments(p, "en", 1)).unwrap().unwrap();
    let read = |db: &MemoryStore| read_post(db, &shown);
    let none = read(&db);
    assert!(
        !none.open,
        "switches on by default, but no Turnstile: no form"
    );
    assert_eq!(none.turnstile_key, "");
    run(db.put_setting(plumblog_store::TURNSTILE_SITE_KEY, "\"site-key\"", 2)).unwrap();
    run(db.put_setting(plumblog_store::ORIGIN_KEY, "\"https://example.org\"", 3)).unwrap();
    let on = read(&db);
    assert!(on.open, "unset switch is on, Turnstile ready");
    assert_eq!(on.turnstile_key, "site-key");
    run(db.put_setting(plumblog_store::comment::SETTING_ENABLED, "false", 4)).unwrap();
    let off = read(&db);
    assert!(!off.open);
    assert_eq!(off.items.len(), 1);
    run(db.put_setting(plumblog_store::comment::SETTING_ENABLED, "true", 5)).unwrap();
    let mut closed = shown.clone();
    closed.comments_enabled = false;
    assert!(!read_post(&db, &closed).open, "post switch off: no form");
}

/// #448: a post with comments switched off and nothing approved shows no comment section at
/// all (an empty "Comments" heading reads as an open thread); either switch off keeps the
/// approved comments readable.
#[test]
fn closed_post_without_comments_gets_no_section() {
    use super::db::ExtSource;
    use plumblog_store::{CommentStatus, CommentStore, NewComment, PostStore, SettingsStore};

    let db = MemoryStore::default();
    run(super::seed::sample_posts(&db)).unwrap();
    let post = run(db.find_post("en", "first-post")).unwrap().unwrap();
    let mut shown = run(SampleSource::get().post("en", "first-post"))
        .unwrap()
        .unwrap()
        .post;
    shown.id = post.id;
    shown.comments_enabled = false;
    let read = |db: &MemoryStore, p: &_| run(Db(db).comments(p, "en", 1)).unwrap();
    assert!(
        read(&db, &shown).is_none(),
        "post switch off, none approved"
    );
    let mut open = shown.clone();
    open.comments_enabled = true;
    run(db.put_setting(plumblog_store::comment::SETTING_ENABLED, "false", 2)).unwrap();
    assert!(read(&db, &open).is_none(), "site switch off, none approved");
    run(db.add_comment(NewComment {
        post_id: post.id,
        parent_id: None,
        author_name: "A".into(),
        body: "kept".into(),
        body_html: Some("<p>kept</p>\n".into()),
        status: CommentStatus::Approved,
        created_at: 1,
        links: plumblog_store::CommentRefs::default(),
    }))
    .unwrap();
    let kept = read(&db, &shown).expect("approved comments stay readable");
    assert!(!kept.open);
    assert_eq!(kept.items.len(), 1);
}

#[test]
fn a_theme_that_fails_on_a_real_post_falls_back_to_the_default() {
    use super::render_with;
    use plumblog_render::Theme;
    // The default's files with a post template that loads but fails on real data.
    let files: Vec<(&str, String)> = super::source::THEME_FILES
        .iter()
        .map(|(p, t)| {
            let t = if *p == "templates/post.html" {
                t.replace(
                    "<h1>{{ post.title }}</h1>",
                    "<h1>{{ post.nope.deeper }}</h1>",
                )
            } else {
                (*t).to_owned()
            };
            (*p, t)
        })
        .collect();
    assert!(files.iter().any(|(_, t)| t.contains("post.nope.deeper")));
    let refs: Vec<(&str, &str)> = files.iter().map(|(p, t)| (*p, t.as_str())).collect();
    let fragile = Theme::load(&refs.as_slice(), None, Vec::new(), "/_theme/x/assets").unwrap();
    let src = SampleSource::get();
    let db = MemoryStore::default();
    let path = format!("/{}", src.all_posts()[0].slug);
    let home = run(render_with(&fragile, src, &Db(&db), &Db(&db), "/", ""));
    assert!(matches!(home, Ok(Outcome::Page { status: 200, .. })));
    let err = run(render_with(&fragile, src, &Db(&db), &Db(&db), &path, "")).unwrap_err();
    let super::RenderError::Theme(err) = err else {
        panic!("a template error is a theme error: {err:?}");
    };
    let base = crate::theme_runtime::fallback_from("x", &path, &err).expect("the default");
    match run(render_with(base, src, &Db(&db), &Db(&db), &path, "")).unwrap() {
        Outcome::Page { status, body, .. } => {
            assert_eq!(status, 200);
            assert!(body.contains(&src.all_posts()[0].title), "{body}");
        }
        Outcome::Redirect(to)
        | Outcome::Stored(to)
        | Outcome::TempRedirect(to)
        | Outcome::ExternalRedirect(to) => {
            panic!("redirected to {to}")
        }
    }
}

/// The prerender budgets a sitemap by `sitemap_reads`, kept by hand: it must equal the store
/// reads the sitemap makes (each `ReaderSource` method is one query, see its doc), or a feature
/// that adds a read (author pages did) silently under-counts. Add the read, then raise the
/// constant.
#[test]
fn sitemap_reads_match_the_budget() {
    let f = Fixture::new(|_, _| {});
    let (status, _, _) = get_from(&f, "/sitemap.xml");
    assert_eq!(status, 200);
    assert_eq!(
        f.reads.get(),
        super::prerender::sitemap_reads(2),
        "the sitemap's store reads changed: update sitemap_reads in prerender.rs"
    );
}

/// The years are read once per language, so a four-language site costs two reads more.
#[test]
fn sitemap_reads_grow_with_the_languages() {
    let f = Fixture::new(|_, s| {
        s.languages = ["en", "vi", "fr", "de"].map(str::to_owned).to_vec();
    });
    let (status, _, _) = get_from(&f, "/sitemap.xml");
    assert_eq!(status, 200);
    assert_eq!(f.reads.get(), super::prerender::sitemap_reads(4));
}
