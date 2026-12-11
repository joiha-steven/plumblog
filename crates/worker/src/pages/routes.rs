//! Reader URLs, in one place: parsing a path and building the links pages point to.
//!
//! `/` and `/page/N` home, `/<lang>/` and `/<lang>/page/N` a language's home, `/<slug>` post in the default language, `/<lang>/<slug>` in another, `/tag/<slug>`, `/series/<slug>`, `/author/<slug>` (and
//! `/<lang>/tag/<slug>`, `/<lang>/series/<slug>`, `/<lang>/author/<slug>` for another language) and `/archive/<year>` (each with
//! `/page/N`). Redirect targets are always built here as `/`-rooted paths with no `//`, so a
//! request path can never turn into an off-site `Location`. A slug is matched decoded and
//! every link carries it percent-encoded ([`plumblog_model::slug::encode_path`]).
//! `/tag`, `/series` and `/<lang>/tag`, `/<lang>/series` list every tag or series of a language,
//! `/archive` every year. `/search?q=` and `/<lang>/search?q=`. The names in [`RESERVED`] cannot be post slugs.

use plumblog_model::slug::{self, decode_segment, encode_path};
use plumblog_store::READER_MAX_OFFSET;

/// Which listing a tag, series or author route is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taxon {
    Tag,
    Series,
    Author,
}

impl Taxon {
    pub(super) const fn segment_name(self) -> &'static str {
        match self {
            Self::Tag => "tag",
            Self::Series => "series",
            Self::Author => "author",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Home {
        page: usize,
    },
    /// `/<lang>/` and `/<lang>/page/N`. Whether `lang` is a site language, and not the default
    /// (whose home is `/`), only the page knows.
    LangHome {
        lang: String,
        page: usize,
    },
    /// `/<lang>/page/1`: a redirect to `/<lang>/` for a site language, else not a page.
    LangFirstPage {
        lang: String,
    },
    /// `lang` is `None` for `/<slug>` (the default language, which only the page knows).
    Post {
        lang: Option<String>,
        slug: String,
    },
    /// `/<slug>/comments/N` and `/<lang>/<slug>/comments/N`: the post with its Nth page of older
    /// comments (`/comments/1` is the post itself, a redirect).
    CommentPage {
        lang: Option<String>,
        slug: String,
        page: usize,
    },
    /// `/tag/<slug>` (`lang` `None`: the default language) and `/<lang>/tag/<slug>`, with
    /// `/page/N`. Whether `lang` is a site language, and not the default (whose pages are at
    /// the root), only the page knows.
    Tag {
        lang: Option<String>,
        slug: String,
        page: usize,
    },
    /// As [`Route::Tag`], for `/series/<slug>` and `/<lang>/series/<slug>`.
    Series {
        lang: Option<String>,
        slug: String,
        page: usize,
    },
    /// As [`Route::Tag`], for `/author/<slug>` and `/<lang>/author/<slug>`: `slug` is the
    /// user's page slug.
    Author {
        lang: Option<String>,
        slug: String,
        page: usize,
    },
    /// `/<lang>/tag/<slug>/page/1` and the series and author forms: a redirect to the page-less URL of a
    /// site language (the default language's is the root), else not a page.
    TaxonFirstPage {
        kind: Taxon,
        lang: String,
        slug: String,
    },
    /// `/archive/<year>` (`lang` `None`: the default language) and `/<lang>/archive/<year>`,
    /// with `/page/N`. While `multilang` is off the archive lists every group once and only
    /// the root form exists; whether `lang` is a site language only the page knows.
    Archive {
        lang: Option<String>,
        year: i32,
        page: usize,
    },
    /// `/<lang>/archive/<year>/page/1` of a site language: a redirect to the page-less URL.
    ArchiveFirstPage {
        lang: Option<String>,
        year: i32,
    },
    /// `/tag`, `/series` (`lang` `None`: the default language) and `/<lang>/tag`,
    /// `/<lang>/series`. Whether `lang` is a site language only the page knows.
    TaxonIndex {
        kind: Taxon,
        lang: Option<String>,
    },
    /// `/archive` and `/<lang>/archive`: the years with posts (in `lang`'s own posts while
    /// `multilang` is `by_lang`).
    ArchiveIndex {
        lang: Option<String>,
    },
    /// `/feed.xml` (Atom), `/rss.xml`, `/feed.json`; `/<lang>/...` for other languages.
    Feed {
        lang: Option<String>,
        format: FeedFormat,
    },
    /// `/search?q=` (`lang` `None`: the default language) and `/<lang>/search?q=`: the query
    /// string is read by the caller, not routed. Whether `lang` is a site language, and not the
    /// default (whose search is `/search`), only the page knows.
    Search {
        lang: Option<String>,
    },
    Sitemap,
    Robots,
    Llms,
    /// `/icon.svg` (the plumblog mark), `/manifest.webmanifest` and `/favicon.ico` (a redirect
    /// to the site icon). The dots keep them out of the post slug space.
    Icon,
    /// `/icon-maskable.svg`: the mark on a plate with padding, for the manifest's maskable entry.
    IconMaskable,
    /// `/apple-touch-icon.png`, `/icon-192.png`, `/icon-512.png`: the admin's PNG rendering of
    /// the icon at this size, served only while it is current.
    IconPng(u16),
    Manifest,
    Favicon,
    /// One canonical URL per page: `/page/1` and trailing slashes redirect.
    Redirect(String),
    NotFound,
}

/// The taxon of an index page's path segment (`tag` or `series`).
fn index_kind(segment: &str) -> Taxon {
    if segment == "tag" {
        Taxon::Tag
    } else {
        Taxon::Series
    }
}

pub fn parse(path: &str) -> Route {
    // Empty segments and backslashes are never our URLs, and `//host` would be scheme-relative
    // in a redirect. Encoded slashes are refused too: decoded later they mean the same thing.
    let lower = path.to_ascii_lowercase();
    if !path.starts_with('/')
        || path.contains("//")
        || path.contains('\\')
        || lower.contains("%2f")
        || lower.contains("%5c")
    {
        return Route::NotFound;
    }
    if path != "/" && path.ends_with('/') {
        let lang = &path[1..path.len() - 1];
        if is_lang(lang) && !RESERVED.contains(&lang) {
            return Route::LangHome {
                lang: lang.to_owned(),
                page: 1,
            };
        }
        // One trailing slash only (no `//` above), so the target is a non-empty `/x` path.
        return Route::Redirect(path[..path.len() - 1].to_owned());
    }
    // Slugs of any script arrive percent-encoded; every segment is matched decoded, and one
    // that does not decode (malformed, not UTF-8, an encoded ASCII byte) is no page.
    let Some(decoded) = path
        .trim_start_matches('/')
        .split('/')
        .map(decode_segment)
        .collect::<Option<Vec<String>>>()
    else {
        return Route::NotFound;
    };
    let parts: Vec<&str> = decoded.iter().map(String::as_str).collect();
    segments(&parts)
}

/// Where a reader request spelled other than the one way our links spell it (lower or mixed
/// hex, raw non-ASCII bytes) is sent: the [`encode_path`] form, or `None` when `path` is that
/// form already, or is no page however spelled. Decoding takes either hex case, so without
/// this every spelling would be its own render, Cache API entry and R2 object, and random
/// spellings would fill both; pure, so it runs before any store read. A spelling that is a
/// trailing-slash redirect goes straight to the final path, one hop.
pub fn canonical(path: &str) -> Option<String> {
    let to = encode_path(path);
    if to == path {
        return None;
    }
    match parse(&to) {
        Route::NotFound => None,
        Route::Redirect(next) => Some(next),
        _ => Some(to),
    }
}

/// The route of a path's decoded segments.
#[expect(clippy::too_many_lines, reason = "one match over every path shape")]
fn segments(parts: &[&str]) -> Route {
    match parts {
        [""] => Route::Home { page: 1 },
        ["page", n] => match page_number(n) {
            Some(1) => Route::Redirect(home_page(1)),
            Some(page) => Route::Home { page },
            None => Route::NotFound,
        },
        [kind @ ("tag" | "series" | "author"), slug, rest @ ..]
            if is_slug(slug) && is_paging(rest) =>
        {
            taxon(kind, None, slug, rest)
        }
        [lang, kind @ ("tag" | "series" | "author"), slug, rest @ ..]
            if is_lang(lang) && !RESERVED.contains(lang) && is_slug(slug) && is_paging(rest) =>
        {
            taxon(kind, Some(lang), slug, rest)
        }
        // `/series` is not owned (see `is_owned`): the page serves a post stored with the slug first.
        [kind @ ("tag" | "series")] => Route::TaxonIndex {
            kind: index_kind(kind),
            lang: None,
        },
        ["archive"] => Route::ArchiveIndex { lang: None },
        [lang, "archive"] if is_lang(lang) && !RESERVED.contains(lang) => Route::ArchiveIndex {
            lang: Some((*lang).to_owned()),
        },
        [lang, kind @ ("tag" | "series")] if is_lang(lang) && !RESERVED.contains(lang) => {
            Route::TaxonIndex {
                kind: index_kind(kind),
                lang: Some((*lang).to_owned()),
            }
        }
        ["archive", y] => match year(y) {
            Some(year) => Route::Archive {
                lang: None,
                year,
                page: 1,
            },
            None => Route::NotFound,
        },
        ["archive", y, "page", n] => match (year(y), page_number(n)) {
            (Some(year), Some(1)) => Route::Redirect(archive(year, 1)),
            (Some(year), Some(page)) => Route::Archive {
                lang: None,
                year,
                page,
            },
            _ => Route::NotFound,
        },
        [lang, "archive", y] if is_lang(lang) && !RESERVED.contains(lang) => match year(y) {
            Some(year) => Route::Archive {
                lang: Some((*lang).to_owned()),
                year,
                page: 1,
            },
            None => Route::NotFound,
        },
        [lang, "archive", y, "page", n] if is_lang(lang) && !RESERVED.contains(lang) => {
            match (year(y), page_number(n)) {
                (Some(year), Some(1)) => Route::ArchiveFirstPage {
                    lang: Some((*lang).to_owned()),
                    year,
                },
                (Some(year), Some(page)) => Route::Archive {
                    lang: Some((*lang).to_owned()),
                    year,
                    page,
                },
                _ => Route::NotFound,
            }
        }
        [lang, "page", n] if is_lang(lang) && !RESERVED.contains(lang) => match page_number(n) {
            Some(1) => Route::LangFirstPage {
                lang: (*lang).to_owned(),
            },
            Some(page) => Route::LangHome {
                lang: (*lang).to_owned(),
                page,
            },
            None => Route::NotFound,
        },
        ["search"] => Route::Search { lang: None },
        [lang, "search"] if is_lang(lang) && !RESERVED.contains(lang) => Route::Search {
            lang: Some((*lang).to_owned()),
        },
        ["sitemap.xml"] => Route::Sitemap,
        ["robots.txt"] => Route::Robots,
        ["llms.txt"] => Route::Llms,
        ["icon.svg"] => Route::Icon,
        ["icon-maskable.svg"] => Route::IconMaskable,
        [file] if icon_png_size(file).is_some() => Route::IconPng(icon_png_size(file).unwrap_or(0)),
        ["manifest.webmanifest"] => Route::Manifest,
        ["favicon.ico"] => Route::Favicon,
        [file] if FeedFormat::from_file(file).is_some() => Route::Feed {
            lang: None,
            format: FeedFormat::from_file(file).unwrap_or(FeedFormat::Atom),
        },
        [lang, file] if is_lang(lang) && FeedFormat::from_file(file).is_some() => Route::Feed {
            lang: Some((*lang).to_owned()),
            format: FeedFormat::from_file(file).unwrap_or(FeedFormat::Atom),
        },
        [slug] if is_slug(slug) && !is_owned(slug) => Route::Post {
            lang: None,
            slug: (*slug).to_owned(),
        },
        [lang, slug] if is_lang(lang) && !RESERVED.contains(lang) && is_slug(slug) => Route::Post {
            lang: Some((*lang).to_owned()),
            slug: (*slug).to_owned(),
        },
        [slug, "comments", n] if is_slug(slug) && !is_owned(slug) && page_number(n).is_some() => {
            Route::CommentPage {
                lang: None,
                slug: (*slug).to_owned(),
                page: page_number(n).unwrap_or(1),
            }
        }
        [lang, slug, "comments", n]
            if is_lang(lang)
                && !RESERVED.contains(lang)
                && is_slug(slug)
                && page_number(n).is_some() =>
        {
            Route::CommentPage {
                lang: Some((*lang).to_owned()),
                slug: (*slug).to_owned(),
                page: page_number(n).unwrap_or(1),
            }
        }
        _ => Route::NotFound,
    }
}

/// The names the router answers itself at `/<lang>/<name>` (the language's archive, tag and
/// series indexes and search), so a post saved with one of them as slug is not readable at
/// `/<lang>/<slug>`. Every other word there is a post (pinned by a test against [`route`]).
const LANG_OWNED: [&str; 4] = ["archive", "tag", "series", "search"];

/// Whether `/<lang>/<slug>` is answered by the router rather than by a post.
#[must_use]
pub fn is_lang_owned(slug: &str) -> bool {
    LANG_OWNED.contains(&slug)
}

/// The language (`None`: the default) and slug of `/<slug>/comments` or
/// `/<lang>/<slug>/comments`, where a post's comment form posts (POST only; GET there is a
/// 404 like any unknown path).
pub fn comment_form(path: &str) -> Option<(Option<String>, String)> {
    let rest = path.strip_prefix('/')?.strip_suffix("/comments")?;
    let (lang, raw) = match rest.split_once('/') {
        None => (None, rest),
        Some((lang, slug)) => (Some(lang), slug),
    };
    let slug = decode_segment(raw)?;
    let ok = match lang {
        None => is_slug(&slug) && !is_owned(&slug),
        Some(l) => is_lang(l) && !RESERVED.contains(&l) && is_slug(&slug),
    };
    ok.then(|| (lang.map(str::to_owned), slug))
}

/// The post's `n`th page of comments: the post itself for 1, else `/<post>/comments/N`.
pub fn comments_page(post_url: &str, n: usize) -> String {
    if n <= 1 {
        post_url.to_owned()
    } else {
        format!("{post_url}/comments/{n}")
    }
}

/// Where a post's comment form posts.
pub fn comments(lang: &str, default_lang: &str, slug: &str) -> String {
    format!("{}/comments", post_in(lang, default_lang, slug))
}

/// First path segments the router, the static assets or the API own, so none is a language
/// and none is a new post slug in the default language (the posts API refuses them from this
/// list). Two names (`series`, `author`) are not single-segment pages: a post that already has
/// the slug stays reachable, see [`is_owned`].
pub(crate) const RESERVED: &[&str] = &[
    "page", "tag", "series", "author", "archive", "search", "theme", "plugin", "media", "admin",
    "api", "healthz",
];

/// Whether `/<slug>` (one segment) belongs to the router rather than to a post. `series` and
/// `author` are reserved for new posts but `/series` and `/author` alone are not owned: only
/// `/series/<slug>` and `/author/<slug>` are, so a default-language post that already has the
/// slug (stored before those pages) stays served. (`search` is owned: the posts API refused it
/// in the default language before.)
fn is_owned(slug: &str) -> bool {
    !matches!(slug, "series" | "author") && RESERVED.contains(&slug)
}

/// What follows `/tag/<slug>`, `/series/<slug>` or `/author/<slug>`: nothing, or `/page/N`.
fn is_paging(rest: &[&str]) -> bool {
    matches!(rest, [] | ["page", _])
}

/// A tag, series or author route; `/page/1` is the page without it.
fn taxon(kind: &str, lang: Option<&str>, slug: &str, rest: &[&str]) -> Route {
    let kind = match kind {
        "tag" => Taxon::Tag,
        "author" => Taxon::Author,
        _ => Taxon::Series,
    };
    let (lang_owned, slug_owned) = (lang.map(str::to_owned), slug.to_owned());
    let page = match rest {
        [] => 1,
        [_, n] => match page_number(n) {
            Some(1) => {
                return match lang {
                    Some(l) => Route::TaxonFirstPage {
                        kind,
                        lang: l.to_owned(),
                        slug: slug_owned,
                    },
                    None => Route::Redirect(taxon_in(kind, None, slug, 1)),
                };
            }
            Some(p) => p,
            None => return Route::NotFound,
        },
        _ => return Route::NotFound,
    };
    match kind {
        Taxon::Tag => Route::Tag {
            lang: lang_owned,
            slug: slug_owned,
            page,
        },
        Taxon::Series => Route::Series {
            lang: lang_owned,
            slug: slug_owned,
            page,
        },
        Taxon::Author => Route::Author {
            lang: lang_owned,
            slug: slug_owned,
            page,
        },
    }
}

/// Page `n` of a tag or series page: the default language's at the root, another's under
/// `/<lang>/` (`lang` `None` is the root).
fn taxon_in(kind: Taxon, lang: Option<&str>, slug: &str, n: usize) -> String {
    let prefix = lang.map_or_else(String::new, |l| format!("/{l}"));
    let seg = kind.segment_name();
    let slug = encode_path(slug);
    if n <= 1 {
        format!("{prefix}/{seg}/{slug}")
    } else {
        format!("{prefix}/{seg}/{slug}/page/{n}")
    }
}

/// The index page of tags or series in `lang`: `/tag`, `/series` for the default language,
/// else `/<lang>/tag`, `/<lang>/series`.
pub fn taxon_index_in(kind: Taxon, lang: &str, default_lang: &str) -> String {
    let prefix = if lang == default_lang {
        String::new()
    } else {
        format!("/{lang}")
    };
    format!("{prefix}/{}", kind.segment_name())
}

/// The default language's archive index.
pub const ARCHIVE_INDEX: &str = "/archive";

/// The archive index of `lang`: `/archive` for the default language, else `/<lang>/archive`.
pub fn archive_index_in(lang: &str, default_lang: &str) -> String {
    if lang == default_lang {
        ARCHIVE_INDEX.to_owned()
    } else {
        format!("/{lang}{ARCHIVE_INDEX}")
    }
}

/// Page `n` of the archive of `year` in `lang`: the root form for the default language.
pub fn archive_in(lang: &str, default_lang: &str, year: i32, n: usize) -> String {
    if lang == default_lang {
        archive(year, n)
    } else {
        format!("/{lang}{}", archive(year, n))
    }
}

/// Page `n` of tag `slug` in `lang`: `/tag/<slug>` for the default language, else
/// `/<lang>/tag/<slug>`.
pub fn tag_in(lang: &str, default_lang: &str, slug: &str, n: usize) -> String {
    taxon_in(Taxon::Tag, (lang != default_lang).then_some(lang), slug, n)
}

/// As [`tag_in`] for a series page.
pub fn series_in(lang: &str, default_lang: &str, slug: &str, n: usize) -> String {
    taxon_in(
        Taxon::Series,
        (lang != default_lang).then_some(lang),
        slug,
        n,
    )
}

/// As [`tag_in`] for an author page (`slug` is the user's page slug).
pub fn author_in(lang: &str, default_lang: &str, slug: &str, n: usize) -> String {
    taxon_in(
        Taxon::Author,
        (lang != default_lang).then_some(lang),
        slug,
        n,
    )
}

/// The generated site mark; `/favicon.ico` and the manifest point here when no icon is set.
pub const ICON: &str = "/icon.svg";
pub const ICON_MASKABLE: &str = "/icon-maskable.svg";
/// The PNG icon paths by size (`plumblog_model::api::ICON_PNG_SIZES`): 180 is the iOS home
/// screen icon, at the name iOS also asks for unprompted.
pub const ICON_PNGS: [(u16, &str); 3] = [
    (180, "/apple-touch-icon.png"),
    (192, "/icon-192.png"),
    (512, "/icon-512.png"),
];

/// The size of the PNG icon at `/<file>`, if it is one.
fn icon_png_size(file: &str) -> Option<u16> {
    ICON_PNGS
        .iter()
        .find(|(_, path)| path.strip_prefix('/') == Some(file))
        .map(|(size, _)| *size)
}

/// The default language's search page; results are `?q=` on it.
pub const SEARCH: &str = "/search";

/// The sitemap (`Route::Sitemap`).
pub const SITEMAP: &str = "/sitemap.xml";

/// A language's search page: the default language's at the root, any other under `/<lang>/`.
pub fn search_in(lang: &str, default_lang: &str) -> String {
    if lang == default_lang {
        SEARCH.to_owned()
    } else {
        format!("/{lang}{SEARCH}")
    }
}

/// A decoded segment that may name a stored slug ([`slug::is_legacy_or_valid`], so slugs
/// stored under the old rule keep their URLs); anything else is a 404 without a storage lookup.
fn is_slug(s: &str) -> bool {
    slug::is_legacy_or_valid(s, READ_MAX)
}

/// The longest slug the reader looks up, in chars.
const READ_MAX: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedFormat {
    Atom,
    Rss,
    Json,
}

impl FeedFormat {
    const ALL: [Self; 3] = [Self::Atom, Self::Rss, Self::Json];

    pub const fn file(self) -> &'static str {
        match self {
            Self::Atom => "feed.xml",
            Self::Rss => "rss.xml",
            Self::Json => "feed.json",
        }
    }

    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Atom => "application/atom+xml; charset=utf-8",
            Self::Rss => "application/rss+xml; charset=utf-8",
            Self::Json => "application/feed+json; charset=utf-8",
        }
    }

    fn from_file(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.file() == name)
    }
}

pub(super) use plumblog_model::is_lang;

/// The default language's feeds live at the root; others under `/<lang>/`.
pub fn feed(lang: Option<&str>, format: FeedFormat) -> String {
    match lang {
        Some(l) => format!("/{l}/{}", format.file()),
        None => format!("/{}", format.file()),
    }
}

fn year(s: &str) -> Option<i32> {
    s.parse::<i32>().ok().filter(|y| s.len() == 4 && *y > 0)
}

/// `2`..; leading zeros and absurd numbers are not pages.
fn page_number(s: &str) -> Option<usize> {
    if s.starts_with('0') || s.len() > 6 {
        return None;
    }
    s.parse().ok().filter(|n| *n >= 1)
}

pub fn home_page(n: usize) -> String {
    if n <= 1 {
        "/".to_owned()
    } else {
        format!("/page/{n}")
    }
}

/// A language's home: `/<lang>/`, then `/<lang>/page/N`. The default language's is
/// [`home_page`]; see [`home_in`].
pub fn lang_home(lang: &str, n: usize) -> String {
    if n <= 1 {
        format!("/{lang}/")
    } else {
        format!("/{lang}/page/{n}")
    }
}

/// Page `n` of the home of `lang`: the root for the default language, else under `/<lang>/`.
pub fn home_in(lang: &str, default_lang: &str, n: usize) -> String {
    if lang == default_lang {
        home_page(n)
    } else {
        lang_home(lang, n)
    }
}

pub fn post(slug: &str) -> String {
    format!("/{}", encode_path(slug))
}

/// A post's URL: the default language at the root, any other under `/<lang>/`.
pub fn post_in(lang: &str, default_lang: &str, slug: &str) -> String {
    if lang == default_lang {
        post(slug)
    } else {
        format!("/{lang}/{}", encode_path(slug))
    }
}

pub fn archive(year: i32, n: usize) -> String {
    if n <= 1 {
        format!("/archive/{year}")
    } else {
        format!("/archive/{year}/page/{n}")
    }
}

/// Which page of a paged list page `n` is, for a list of `total` posts at `per` a page: the
/// number and the count of pages (at least 1: an empty list is one empty page). Pages past
/// the offset cap are a 404, so they are not counted.
pub fn paging(n: usize, per: usize, total: usize) -> Option<plumblog_render::Paging> {
    let reachable = total.min(READER_MAX_OFFSET as usize);
    Some(plumblog_render::Paging {
        number: u32::try_from(n).ok()?,
        count: u32::try_from(reachable.div_ceil(per.max(1)).max(1)).ok()?,
    })
}

#[cfg(test)]
mod paging_tests {
    use super::paging;

    #[test]
    fn the_count_stops_at_the_last_page_that_is_served() {
        let count = |per, total| paging(1, per, total).unwrap().count;
        assert_eq!(count(10, 0), 1, "an empty list is one page");
        assert_eq!(count(10, 41), 5);
        assert_eq!(count(10, 25_000), 1000, "pages past offset 10000 are 404");
        assert_eq!(count(7, 25_000), 1429, "ceil(10000 / 7)");
    }
}
