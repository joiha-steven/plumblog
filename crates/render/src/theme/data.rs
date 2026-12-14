//! The serialized data the templates see, and the helpers that shape it.

use super::*;

#[derive(Serialize)]
pub(super) struct Context<'a> {
    pub(super) site: &'a Site,
    pub(super) page: PageData<'a>,
    pub(super) theme: ThemeData<'a>,
}

#[derive(Serialize)]
pub(super) struct ThemeData<'a> {
    pub(super) css: &'a str,
    /// `css` without the post-only rules.
    pub(super) list_css: &'a str,
    pub(super) js: &'a [String],
    pub(super) preload: Vec<&'a str>,
    pub(super) colors: &'a Colors,
    pub(super) options: &'a BTreeMap<String, Json>,
    /// The theme's `image_sizes`: the `sizes` of its images.
    pub(super) image_sizes: &'a str,
}

/// Starts the comment that names the enabled plugins' declared hosts at the end of a page
/// (read by `pages/script_policy.rs` in the Worker, which removes it).
pub const SCRIPT_HOSTS_MARK: &str = "<!--pb-script-hosts:";

/// Brackets text that came from a reader or an author (a post's body, a comment): the Worker's
/// script policy takes no script, handler or URL from inside, so markup that slipped through
/// the sanitizer is never allowed to run. Whatever is inside that looks like either mark is
/// defused by [`untrusted`].
pub const UNTRUSTED_OPEN: &str = "<!--pb-u-->";
pub const UNTRUSTED_CLOSE: &str = "<!--/pb-u-->";

/// `html` between the two marks, with any mark text inside it defused.
pub(super) fn untrusted(html: &str) -> String {
    let safe = html
        .replace("<!--pb-u", "<!--pb-x")
        .replace("<!--/pb-u", "<!--/pb-x");
    format!("{UNTRUSTED_OPEN}{safe}{UNTRUSTED_CLOSE}")
}

/// One render and what the Worker should log about it.
#[derive(Debug)]
pub struct Report {
    pub html: String,
    /// `(lang, key)` asked for and found in no locale, each once (`i18n.missing_key`).
    pub missing: Vec<(String, String)>,
    /// Plugin partials left out of this page, one line each (`plugin.broken ...`).
    pub problems: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct HomeData<'a> {
    pub(super) posts: Vec<EntryData<'a>>,
    pub(super) older_url: Option<&'a str>,
    pub(super) newer_url: Option<&'a str>,
    /// This page of the list and how many there are; 0 and 0 when the page is not one of a run.
    pub(super) page_number: u32,
    pub(super) page_count: u32,
}

#[derive(Serialize)]
pub(super) struct PostPage<'a> {
    pub(super) post: PostData<'a>,
    /// Absent (not null) when comments are off, so `{% if comments %}` reads naturally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) comments: Option<CommentsData<'a>>,
}

/// A series page's template data; its own description is the page's, else the site's.
pub(super) fn series_data<'a>(
    site: &Site,
    series: &'a crate::Link,
    description: &'a str,
    posts: Vec<EntryData<'a>>,
    prev_url: Option<&'a str>,
    next_url: Option<&'a str>,
    parts: Option<usize>,
) -> (PageKind, String, Value) {
    let meta = if description.trim().is_empty() {
        site.description.clone()
    } else {
        description.to_owned()
    };
    let data = SeriesData {
        series,
        series_description: description,
        posts,
        prev_url,
        next_url,
        parts: parts.unwrap_or(0),
    };
    (PageKind::Series, meta, ser(data))
}

#[derive(Serialize)]
pub(super) struct AuthorData<'a> {
    pub(super) author: &'a crate::Link,
    pub(super) posts: Vec<EntryData<'a>>,
    pub(super) older_url: Option<&'a str>,
    pub(super) newer_url: Option<&'a str>,
    /// This page of the list and how many there are; 0 and 0 when the page is not one of a run.
    pub(super) page_number: u32,
    pub(super) page_count: u32,
}

#[derive(Serialize)]
pub(super) struct SeriesData<'a> {
    pub(super) series: &'a crate::Link,
    /// Not `description`: base.html sets that name to the meta text, which falls back to the
    /// site tagline.
    pub(super) series_description: &'a str,
    pub(super) posts: Vec<EntryData<'a>>,
    pub(super) prev_url: Option<&'a str>,
    pub(super) next_url: Option<&'a str>,
    /// The series' posts in all, whatever page this is; 0 when unknown.
    pub(super) parts: usize,
}

#[derive(Serialize)]
pub(super) struct IndexData<'a> {
    pub(super) items: &'a [IndexItem],
}

#[derive(Serialize)]
pub(super) struct YearsData<'a> {
    pub(super) years: &'a [YearItem],
}

#[derive(Serialize)]
pub(super) struct ArchiveData<'a> {
    pub(super) year: i32,
    pub(super) posts: Vec<EntryData<'a>>,
    pub(super) years: &'a [crate::Link],
    pub(super) older_url: Option<&'a str>,
    pub(super) newer_url: Option<&'a str>,
    /// This page of the list and how many there are; 0 and 0 when the page is not one of a run.
    pub(super) page_number: u32,
    pub(super) page_count: u32,
}

#[derive(Serialize)]
pub(super) struct NotFoundData<'a> {
    pub(super) posts: Vec<EntryData<'a>>,
}

#[derive(Serialize)]
pub(super) struct SubscriptionData<'a> {
    pub(super) subscription: &'a crate::SubscriptionPage,
}

#[derive(Serialize)]
pub(super) struct SearchData<'a> {
    pub(super) query: &'a str,
    pub(super) results: Vec<EntryData<'a>>,
    pub(super) more: bool,
}

/// minijinja's HTML escaping also escapes `/`, which turns every URL into `&#x2f;` noise and
/// adds bytes to each page. Escaping `& < > " '` is what HTML needs (same as `MarkupSafe`).
pub(super) fn html_formatter(
    out: &mut minijinja::Output,
    state: &mut State,
    value: &Value,
) -> Result<(), minijinja::Error> {
    let text = match value.as_str() {
        Some(s) if !value.is_safe() && *state.auto_escape() == minijinja::AutoEscape::Html => s,
        _ => return minijinja::escape_formatter(out, state, value),
    };
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        let rep = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        out.write_str(&text[start..i]).map_err(write_error)?;
        out.write_str(rep).map_err(write_error)?;
        start = i + 1;
    }
    out.write_str(&text[start..]).map_err(write_error)
}

pub(super) fn write_error(e: std::fmt::Error) -> minijinja::Error {
    minijinja::Error::new(minijinja::ErrorKind::WriteFailure, e.to_string())
}

/// The home page's template data; `links` are the older and the newer page.
pub(super) fn home_data<'a>(
    site: &Site,
    posts: Vec<EntryData<'a>>,
    links: (Option<&'a str>, Option<&'a str>),
    paging: Option<crate::Paging>,
) -> (PageKind, String, Value) {
    let (page_number, page_count) = paging.map_or((0, 0), |p| (p.number, p.count));
    plain(
        PageKind::Home,
        site,
        HomeData {
            posts,
            older_url: links.0,
            newer_url: links.1,
            page_number,
            page_count,
        },
    )
}

/// A tag page's template data; `links` are the older and the newer page.
pub(super) fn tag_data<'a>(
    site: &Site,
    tag: &'a crate::Link,
    posts: Vec<EntryData<'a>>,
    links: (Option<&'a str>, Option<&'a str>),
    paging: Option<crate::Paging>,
) -> (PageKind, String, Value) {
    let (page_number, page_count) = paging.map_or((0, 0), |p| (p.number, p.count));
    plain(
        PageKind::Tag,
        site,
        TagData {
            tag,
            is_section: site.sections.iter().any(|s| s.url == tag.url),
            posts,
            older_url: links.0,
            newer_url: links.1,
            page_number,
            page_count,
        },
    )
}

/// An author page's template data; `links` are the older and the newer page.
pub(super) fn author_data<'a>(
    site: &Site,
    author: &'a crate::Link,
    posts: Vec<EntryData<'a>>,
    links: (Option<&'a str>, Option<&'a str>),
    paging: Option<crate::Paging>,
) -> (PageKind, String, Value) {
    let (page_number, page_count) = paging.map_or((0, 0), |p| (p.number, p.count));
    plain(
        PageKind::Author,
        site,
        AuthorData {
            author,
            posts,
            older_url: links.0,
            newer_url: links.1,
            page_number,
            page_count,
        },
    )
}

/// The year archive page's template data.
pub(super) fn archive_data<'a>(
    site: &Site,
    year: i32,
    posts: Vec<EntryData<'a>>,
    years: &'a [crate::Link],
    older_url: Option<&'a str>,
    newer_url: Option<&'a str>,
    paging: Option<crate::Paging>,
) -> (PageKind, String, Value) {
    let (page_number, page_count) = paging.map_or((0, 0), |p| (p.number, p.count));
    plain(
        PageKind::Archive,
        site,
        ArchiveData {
            year,
            posts,
            years,
            older_url,
            newer_url,
            page_number,
            page_count,
        },
    )
}

/// The posts a list page shows as rows; none for a post or an index page.
pub(super) fn listed<'a>(body: &Body<'a>) -> &'a [&'a Post] {
    match body {
        Body::Home { posts, .. }
        | Body::Tag { posts, .. }
        | Body::Author { posts, .. }
        | Body::Series { posts, .. }
        | Body::Archive { posts, .. }
        | Body::Search { posts, .. }
        | Body::NotFound { recent: posts } => posts,
        Body::Post { .. }
        | Body::TagIndex { .. }
        | Body::SeriesIndex { .. }
        | Body::ArchiveIndex { .. }
        | Body::Subscription { .. } => &[],
    }
}

/// A reply subscription link's page: the site's description, like any page without its own.
pub(super) fn subscription_data(
    site: &Site,
    page: &crate::SubscriptionPage,
) -> (PageKind, String, Value) {
    plain(
        PageKind::Subscription,
        site,
        SubscriptionData { subscription: page },
    )
}

/// A page with the site's description and no other meta of its own.
pub(super) fn plain(
    kind: PageKind,
    site: &Site,
    data: impl Serialize,
) -> (PageKind, String, Value) {
    (kind, site.description.clone(), ser(data))
}

pub(super) fn ser<T: Serialize>(v: T) -> Value {
    Value::from(Serde(v))
}

/// `civil` months are 1-12; clamp so a bad timestamp can never index out of bounds.
pub(super) fn page_lang(state: &State) -> String {
    state
        .lookup("page")
        .and_then(|p| p.get_attr("lang").ok())
        .and_then(|l| l.as_str().map(str::to_owned))
        .unwrap_or_else(|| FALLBACK_LANG.to_owned())
}

pub(super) fn kwargs_strings(kwargs: &Kwargs) -> Result<Vec<(String, String)>, minijinja::Error> {
    kwargs
        .args()
        .map(|k| Ok((k.to_owned(), kwargs.get::<Value>(k)?.to_string())))
        .collect()
}
