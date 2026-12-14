//! Template data. Inputs (`Site`, `Post`...) come from the Worker; the private `*Data` structs
//! are what templates see, so every template variable is defined by a Rust type here.

use plumblog_markdown::Rendered;
use plumblog_model::zone::Zone;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Image {
    pub src: String,
    pub srcset: Option<String>,
    pub width: u32,
    pub height: u32,
    pub alt: String,
    /// Other formats of the same image, best first; a template wraps the `<img>` in a
    /// `<picture>` with one `<source>` each.
    pub sources: Vec<ImageSource>,
}

/// One `<source>` of a `<picture>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImageSource {
    pub mime: String,
    pub srcset: String,
}

/// A named link: tags, navigation, archive years.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Link {
    pub name: String,
    pub url: String,
}

/// One language version of a page (hreflang). `url` is site-relative on input, absolute in
/// template data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Alternate {
    pub lang: String,
    pub url: String,
}

/// A language the site offers, for the language switcher.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SiteLanguage {
    pub lang: String,
    /// Site-relative URL of that language's home: where the switcher goes when the page has
    /// no version in it.
    pub home_url: String,
}

/// One entry of `page.languages`, the switcher. `url` is site-relative; the current language
/// is shown without a link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LanguageLink {
    pub lang: String,
    /// The language's own name (endonym) from the theme's `lang.<code>` key, else the code.
    pub name: String,
    pub url: String,
    pub current: bool,
    /// The link goes to a not-translated page (the original under that language's address),
    /// not to a version in that language: the theme gives it no `hreflang`.
    pub notice: bool,
}

/// `site.logo` and `site.logo_dark`. `width` and `height` are the picture's own, `None` when
/// unknown (an SVG, or an address on another website).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Logo {
    pub url: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// The site's name: the logo stands in for the title.
    pub alt: String,
}

/// Site-wide values every page gets as `site`.
#[derive(Clone, Debug, Serialize)]
pub struct Site {
    pub title: String,
    pub description: String,
    /// The site's main language; its versions get `hreflang="x-default"`.
    pub default_lang: String,
    pub home_url: String,
    pub search_url: Option<String>,
    /// Atom feed (the main one); `rss_url` and `json_feed_url` are the same posts.
    pub feed_url: String,
    pub rss_url: String,
    pub json_feed_url: String,
    pub icon_url: String,
    /// The iOS home screen icon (`/apple-touch-icon.png`), only while one is stored for the
    /// current icon; themes link it as `apple-touch-icon`.
    pub touch_icon_url: Option<String>,
    /// The owner's header logo; a theme shows it, or the title while `None`.
    pub logo: Option<Logo>,
    /// The logo for dark color schemes; `None` when the owner has one logo (or none).
    pub logo_dark: Option<Logo>,
    /// Social card image when a page has no cover; site-relative or absolute.
    pub image_url: Option<String>,
    /// Named as the author in feeds and JSON-LD; the site itself when `None`.
    pub author: Option<String>,
    pub footer: String,
    /// The zone that decides which calendar day a post or comment shows. UTC while the site
    /// has none; instants in feeds, the sitemap and JSON-LD stay UTC whatever it is.
    #[serde(skip)]
    pub zone: Zone,
    /// Anonymity mode: JSON-LD and `article:published_time` state the UTC day only
    /// (`feeds::day_only`); the zone is then UTC too.
    #[serde(skip)]
    pub day_only: bool,
    /// The site's current year (`plumblog_model::api::THIS_YEAR_SETTING`), `None` around New
    /// Year or before the daily run stored one: dates in it may drop the year (`date_hide_year`).
    #[serde(skip)]
    pub this_year: Option<i32>,
    pub nav: Vec<NavItem>,
    /// The sections (tags the owner flagged as sections), in the owner's order, linked in the
    /// page's language; empty for none. A section's page may list no post in that language.
    pub sections: Vec<SectionLink>,
    /// The footer menu (`site_footer_menu`), the same items as `nav`; empty for none.
    pub footer_nav: Vec<NavItem>,
    /// The index pages that exist in the page's language; each `None` when it would be empty.
    pub indexes: SiteIndexes,
    /// Every language the site offers, the default first; fewer than two shows no switcher.
    pub languages: Vec<SiteLanguage>,
    /// Whether a post in another language than the page's is marked as such: a badge and
    /// `hreflang` in lists, the not-translated notice and `noindex` on its page. False while
    /// the site is in one language (`multilang` off): a post written in another language is
    /// then just a post, and keeps only the `lang` of its own text.
    pub mark_languages: bool,
}

/// One section of the site (`site.sections`): a tag the owner flagged as a section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SectionLink {
    pub slug: String,
    pub name: String,
    /// The tag page in the page's language, the url a tag page of it has.
    pub url: String,
    /// 1-based place among the sections.
    pub order: i64,
}

/// A post's first tag, its primary one (`post.primary_tag` in a post page and in list rows;
/// `None` for a post with no tag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrimaryTag {
    pub slug: String,
    pub name: String,
    /// The tag page, as the tags of the post link it.
    pub url: String,
}

/// [`PrimaryTag`] as templates see it: `slug`, `name`, `url`, and `is_section` (the tag is one
/// of `site.sections`, so a theme may style or link it as a section).
#[derive(Serialize)]
pub(crate) struct PrimaryTagData<'a> {
    pub slug: &'a str,
    pub name: &'a str,
    pub url: &'a str,
    pub is_section: bool,
}

impl<'a> PrimaryTagData<'a> {
    pub fn of(tag: &'a PrimaryTag, sections: &[SectionLink]) -> Self {
        Self {
            slug: &tag.slug,
            name: &tag.name,
            url: &tag.url,
            is_section: sections.iter().any(|s| s.slug == tag.slug),
        }
    }
}

/// A tag page's template data: `tag`, `is_section` (the tag is one of `site.sections`), the
/// posts and the paging links.
#[derive(Serialize)]
pub(crate) struct TagData<'a> {
    pub tag: &'a Link,
    pub is_section: bool,
    pub posts: Vec<EntryData<'a>>,
    pub older_url: Option<&'a str>,
    pub newer_url: Option<&'a str>,
    /// This page of the list and how many there are; 0 and 0 when the page is not one of a run.
    pub page_number: u32,
    pub page_count: u32,
}

/// Links to the tag, series and archive index pages (`/tag`, `/series`, `/archive`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct SiteIndexes {
    pub tags_url: Option<String>,
    pub series_url: Option<String>,
    pub archive_url: Option<String>,
}

/// One row of the tag or series index: the page, and how many posts it lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IndexItem {
    pub name: String,
    pub url: String,
    /// A series' description; empty for a tag or a series without one.
    pub description: String,
    pub count: usize,
}

/// One row of the archive index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct YearItem {
    pub year: i32,
    pub url: String,
    pub count: usize,
}

/// A post related to the one on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelatedPost {
    pub title: String,
    pub url: String,
    /// The post's language: a theme marks a title in another language than the page.
    pub lang: String,
    /// Unix seconds, UTC.
    pub published_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct NavItem {
    pub label: String,
    pub url: String,
    pub current: bool,
    /// `tag`, `page`, `link` or `index` (an index page or the feed): for styling only; every
    /// kind has the same fields.
    pub kind: &'static str,
    /// `noopener` on a link to another site, else empty.
    pub rel: &'static str,
}

/// The origin a site without one configured uses: not a real site, so no page offers an
/// image URL on it (a social card needs an absolute URL the networks can reach).
pub const UNSET_ORIGIN: &str = "http://localhost";

/// Per-request page facts only the router knows.
#[derive(Clone, Debug)]
pub struct PageInfo {
    pub lang: String,
    /// Absolute URL of this page.
    pub canonical: String,
    /// `https://host`, for making site-relative URLs absolute: the site's configured public
    /// origin, never the request's Host header in production.
    pub origin: String,
}

/// What one plugin's server part stored for a page (`plugins.<name>` in page data): `site` on
/// every page, `post` on that post's page. A missing key is not drawn.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PluginResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post: Option<serde_json::Value>,
}

/// Each switched-on server part's results, by plugin name.
pub type PluginResults = std::collections::BTreeMap<String, PluginResult>;

/// The series a post belongs to: its page and the post's place in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SeriesRef {
    pub name: String,
    /// The series page in the post's language.
    pub url: String,
    pub position: Option<i64>,
}

/// The author of a post: the public name and their page in the post's language. An empty
/// `url` means the page does not exist for this post (print the name without a link).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuthorRef {
    pub name: String,
    pub url: String,
}

/// A published post as the reader site needs it. `body` is the HTML stored on save, so reading
/// never parses Markdown.
#[derive(Clone, Debug)]
pub struct Post {
    pub url: String,
    pub title: String,
    pub lang: String,
    /// Unix seconds, UTC.
    pub published_at: i64,
    pub pinned: bool,
    /// A static page (kind `page`), so a theme can leave its publish date out.
    pub is_page: bool,
    /// Written by the author; when empty the stored auto excerpt is cut to `excerpt_words`.
    pub excerpt: Option<String>,
    pub body: Rendered,
    pub tags: Vec<Link>,
    /// The first of the post's tags (its place in the site's sections); `None` without tags.
    pub primary_tag: Option<PrimaryTag>,
    pub cover: Option<Image>,
    pub thumb: Option<Image>,
    /// The media items the body uses, by id; sizes and responsive sources are added to the
    /// body's images when the page is rendered.
    pub media: std::collections::BTreeMap<i64, crate::images::PostImage>,
    /// Other language versions of this post (hreflang, sitemap).
    pub translations: Vec<Alternate>,
    /// Site languages with no version of this post, each with the page the switcher links to
    /// (the original shown with a notice). Set on the post page only.
    pub notices: Vec<Alternate>,
    /// Set on the post page only.
    pub series: Option<SeriesRef>,
    /// Set on the post page only: posts sharing a tag, best first.
    pub related: Vec<RelatedPost>,
    /// `None` for a static page. Set on the post page and on list rows (read with the row);
    /// feeds leave it out.
    pub author: Option<AuthorRef>,
}

/// Which page of a paged list a page is: `number` of `count`, both counted from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paging {
    pub number: u32,
    pub count: u32,
}

/// What a page shows; picks the template.
pub enum Body<'a> {
    Home {
        posts: &'a [&'a Post],
        older_url: Option<String>,
        newer_url: Option<String>,
        /// Which page of the list this is; `None` for a page that is not one of a run.
        paging: Option<Paging>,
    },
    Post {
        post: &'a Post,
        prev: Option<&'a Post>,
        next: Option<&'a Post>,
        /// `None` when the site has comments off: the section is not rendered at all.
        comments: Option<&'a Comments>,
    },
    Tag {
        tag: &'a Link,
        posts: &'a [&'a Post],
        older_url: Option<String>,
        newer_url: Option<String>,
        /// Which page of the list this is; `None` for a page that is not one of a run.
        paging: Option<Paging>,
    },
    /// An author page: `author.name` is the display name, `author.url` its first page.
    Author {
        author: &'a Link,
        posts: &'a [&'a Post],
        older_url: Option<String>,
        newer_url: Option<String>,
        /// Which page of the list this is; `None` for a page that is not one of a run.
        paging: Option<Paging>,
    },
    /// A series page: `series.url` is its first page; `description` may be empty.
    Series {
        series: &'a Link,
        description: &'a str,
        posts: &'a [&'a Post],
        /// Reading order: the page before and the page after.
        prev_url: Option<String>,
        next_url: Option<String>,
        /// How many posts the series has in all (the page shows one page of them); `None` when unknown.
        parts: Option<usize>,
    },
    Archive {
        year: i32,
        posts: &'a [&'a Post],
        years: Vec<Link>,
        older_url: Option<String>,
        newer_url: Option<String>,
        /// Which page of the list this is; `None` for a page that is not one of a run.
        paging: Option<Paging>,
    },
    /// `/tag`: every tag of the page's language, in the order given.
    TagIndex {
        items: &'a [IndexItem],
    },
    /// `/series`: every series of the page's language, in the order given.
    SeriesIndex {
        items: &'a [IndexItem],
    },
    /// `/archive`: every year with posts, in the order given.
    ArchiveIndex {
        years: &'a [YearItem],
    },
    NotFound {
        recent: &'a [&'a Post],
    },
    /// `query` as the reader typed it (empty: show the form only); `more` when the results
    /// were cut at the route's cap.
    Search {
        query: &'a str,
        posts: &'a [&'a Post],
        more: bool,
    },
    /// A reply subscription mail link's page.
    Subscription {
        page: &'a SubscriptionPage,
    },
}

/// What a reply subscription link's page says, already in the page's language: the words are
/// the core's (one source for every theme), the layout the theme's. `action` is the same link,
/// to POST to with `button`; both are empty on a page that only tells (done, or not working).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SubscriptionPage {
    pub title: String,
    pub text: String,
    pub button: String,
    pub action: String,
}

pub use plumblog_comments::{CommentItem, Comments};

#[derive(Serialize)]
pub(crate) struct CommentsData<'a> {
    pub open: bool,
    pub items: Vec<CommentItemData<'a>>,
    pub count: usize,
    pub action_url: &'a str,
    pub turnstile_key: &'a str,
    pub subscribe: bool,
    pub max_length: usize,
    pub name_max_length: usize,
    pub max_links: usize,
    pub more: bool,
    pub page: usize,
    pub older_url: &'a str,
    pub newer_url: &'a str,
}

#[derive(Serialize)]
pub(crate) struct CommentItemData<'a> {
    pub id: i64,
    pub author: &'a str,
    pub owner: bool,
    /// The author's first letter or digit, upper-cased (see [`initial`]); empty when the name has none.
    pub initial: String,
    /// 0..=5, the same for one name everywhere: picks the avatar's hue (never a tracker, no image).
    pub tone: u8,
    pub date_iso: String,
    pub date_display: String,
    pub html: String,
    pub edited: bool,
    pub reply_to: &'a str,
    pub replies: Vec<CommentItemData<'a>>,
}

/// The names a template may read on `comments` and on one comment, read off the serialized view
/// model itself so a new field is known to `blog theme check` the moment it exists.
#[must_use]
pub fn comments_fields() -> (Vec<String>, Vec<String>) {
    let item = || CommentItemData {
        id: 0,
        author: "",
        owner: false,
        initial: String::new(),
        tone: 0,
        date_iso: String::new(),
        date_display: String::new(),
        html: String::new(),
        edited: false,
        reply_to: "",
        replies: Vec::new(),
    };
    let comments = CommentsData {
        open: false,
        items: vec![item()],
        count: 0,
        action_url: "",
        turnstile_key: "",
        subscribe: false,
        max_length: 0,
        name_max_length: 0,
        max_links: 0,
        more: false,
        page: 0,
        older_url: "",
        newer_url: "",
    };
    let keys = |v: serde_json::Value| -> Vec<String> {
        v.as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    };
    let value = serde_json::to_value(&comments).unwrap_or_default();
    let item_value = value["items"][0].clone();
    (keys(value), keys(item_value))
}

/// One post row (`entry.html`).
#[derive(Serialize)]
pub(crate) struct EntryData<'a> {
    pub title: &'a str,
    pub url: &'a str,
    pub lang: &'a str,
    pub pinned: bool,
    pub is_page: bool,
    pub excerpt: String,
    pub date_iso: String,
    pub date_display: String,
    pub year: i32,
    pub reading_minutes: u32,
    pub cover: Option<&'a Image>,
    pub thumb: Option<&'a Image>,
    /// The post's first tag, `null` when it has none; see [`PrimaryTagData`].
    pub primary_tag: Option<PrimaryTagData<'a>>,
    /// The title's first letter or digit, upper-cased (quotes, punctuation, emoji and flags
    /// skipped); empty when it has none. A card without a cover shows it.
    pub initial: String,
    /// The languages the post is written in, itself included, by code; empty unless it has a
    /// translation. A row or a post page shows them as links (`lang_labels` in `entry.html`).
    pub versions: Vec<LangLabel>,
    /// The post's author, `null` when the list read none; a row is one link, so it prints the
    /// name only.
    pub author: Option<&'a AuthorRef>,
}

/// One language of a post, for its label.
#[derive(Serialize)]
pub(crate) struct LangLabel {
    pub lang: String,
    /// The language's own name in the page's language, for the link's title.
    pub name: String,
    pub url: String,
    /// The version this row or page shows: no link.
    pub current: bool,
}

#[derive(Serialize)]
pub(crate) struct PostData<'a> {
    #[serde(flatten)]
    pub entry: EntryData<'a>,
    /// The excerpt when the owner wrote it, whole; `None` for an automatic one, which repeats
    /// the first paragraph, so a theme can show a standfirst without saying the opening twice.
    pub standfirst: Option<&'a str>,
    pub html: &'a str,
    /// The theme loads its code-highlighting script only when this is true.
    pub has_code: bool,
    /// Math is rendered to `MathML` on save; a theme may still want a math stylesheet.
    pub has_math: bool,
    /// The post holds embed markup (`div.embed`).
    pub has_embed: bool,
    /// Headings of levels 2 and 3 as a nested list (a 3 under a 2); ids match the body's.
    pub toc: Vec<TocNode<'a>>,
    /// How many headings `toc` holds in all, so a theme can hide a short one.
    pub toc_entries: usize,
    pub tags: &'a [Link],
    pub series: Option<&'a SeriesRef>,
    /// Who wrote the post; absent for a static page.
    pub author: Option<&'a AuthorRef>,
    pub prev: Option<LinkData<'a>>,
    pub next: Option<LinkData<'a>>,
    pub related: Vec<RelatedData<'a>>,
}

/// One related post (title, link, language, date).
#[derive(Serialize)]
pub(crate) struct RelatedData<'a> {
    pub title: &'a str,
    pub url: &'a str,
    pub lang: &'a str,
    pub date_iso: String,
    pub date_display: String,
}

/// One line of a post's table of contents.
#[derive(Serialize)]
pub(crate) struct TocNode<'a> {
    pub id: &'a str,
    pub text: &'a str,
    pub children: Vec<TocNode<'a>>,
}

/// Headings of levels 2 and 3, nested, and their count. A 3 before any 2 sits at the top.
pub(crate) fn toc_tree(toc: &[plumblog_markdown::TocEntry]) -> (Vec<TocNode<'_>>, usize) {
    let mut tree: Vec<TocNode<'_>> = Vec::new();
    let mut count = 0;
    // Only an h2 takes children: a run of h3s with no h2 before them stays flat.
    let mut last_is_h2 = false;
    for e in toc.iter().filter(|e| matches!(e.level, 2 | 3)) {
        count += 1;
        let node = TocNode {
            id: &e.id,
            text: &e.text,
            children: Vec::new(),
        };
        match tree.last_mut() {
            Some(parent) if e.level == 3 && last_is_h2 => parent.children.push(node),
            _ => {
                last_is_h2 = e.level == 2;
                tree.push(node);
            }
        }
    }
    (tree, count)
}

#[derive(Serialize)]
pub(crate) struct LinkData<'a> {
    pub title: &'a str,
    pub url: &'a str,
    /// The linked post's language, for `lang` on a title in another language than the page.
    pub lang: &'a str,
}

impl<'a> LinkData<'a> {
    /// The pager's link to `p`, if there is one.
    pub(crate) fn of(p: Option<&'a Post>) -> Option<Self> {
        p.map(|p| LinkData {
            title: &p.title,
            url: &p.url,
            lang: &p.lang,
        })
    }
}

/// Calendar date (UTC) of a unix timestamp. Hinnant's days-to-civil, so no date crate is needed.
pub(crate) fn civil(unix: i64) -> (i32, u32, u32) {
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    // Ranges are bounded by the algorithm: d in 1..=31, m in 1..=12.
    (
        i32::try_from(y).unwrap_or(i32::MAX),
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

/// First `max` words of `text`; an ellipsis marks a cut. 0 means no excerpt. The markdown
/// crate's rule, so CJK text (no spaces) is cut by characters, half a word each.
pub(crate) fn cut_words(text: &str, max: usize) -> String {
    plumblog_markdown::excerpt(text, max)
}

/// The first letter or digit of `title`, upper-cased: a leading quote, bracket, emoji or flag
/// is skipped (a regional indicator is not alphanumeric, so a flag never shows half), and a
/// title with none gives `""`. Titles are stored NFC, so one char is the whole letter.
pub(crate) fn initial(title: &str) -> String {
    title
        .chars()
        .find(|c| c.is_alphanumeric())
        .and_then(|c| c.to_uppercase().next())
        .map(String::from)
        .unwrap_or_default()
}

/// A hue slot (0..=5) for a comment author's avatar: a plain sum over the lower-cased name's
/// letters, so a name keeps its color on every page and in every build.
pub(crate) fn tone(name: &str) -> u8 {
    let sum: u32 = name.to_lowercase().chars().map(|c| c as u32).sum();
    (sum % 6) as u8
}

#[cfg(test)]
mod tests {
    use super::{civil, cut_words, initial, toc_tree, tone};

    #[test]
    fn tone_is_stable_and_ignores_case() {
        assert_eq!(tone("Ann"), tone("ann"));
        assert!(tone("Zo\u{eb}") < 6);
        assert_eq!(tone(""), 0);
    }

    #[test]
    fn initial_is_the_first_letter_past_quotes_emoji_and_flags() {
        assert_eq!(initial("Plums"), "P");
        assert_eq!(initial("\u{201c}Why not\u{201d}"), "W");
        assert_eq!(initial("(draft) notes"), "D");
        assert_eq!(initial("\u{1f1fb}\u{1f1f3} Trip"), "T");
        assert_eq!(initial("\u{1f389} 2026 recap"), "2");
        assert_eq!(initial("\u{1edf} \u{0111}\u{00e2}y"), "\u{1ede}");
        assert_eq!(initial("\u{1f389}\u{1f389}"), "");
        assert_eq!(initial(""), "");
    }
    use plumblog_markdown::TocEntry;

    #[test]
    fn toc_nests_h3_only_under_an_h2() {
        let e = |level, id: &str| TocEntry {
            level,
            id: id.into(),
            text: id.into(),
        };
        let toc = [
            e(3, "a"),
            e(3, "b"),
            e(2, "c"),
            e(3, "d"),
            e(4, "x"),
            e(1, "y"),
        ];
        let (tree, n) = toc_tree(&toc);
        assert_eq!(n, 4, "only h2 and h3 count");
        let ids: Vec<_> = tree.iter().map(|t| t.id).collect();
        assert_eq!(ids, ["a", "b", "c"], "b is not under a");
        assert!(tree[0].children.is_empty() && tree[1].children.is_empty());
        assert_eq!(tree[2].children[0].id, "d");
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(951_782_400), (2000, 2, 29));
        assert_eq!(civil(1_772_668_800), (2026, 3, 5));
        assert_eq!(civil(-86_400), (1969, 12, 31));
    }

    #[test]
    fn cuts_at_word_boundary() {
        assert_eq!(cut_words("one two three", 2), "one two\u{2026}");
        assert_eq!(cut_words("one, two, three", 2), "one, two\u{2026}");
        assert_eq!(cut_words("one two", 2), "one two");
        assert_eq!(cut_words("one two", 5), "one two");
        assert_eq!(cut_words("one two", 0), "");
        // No spaces in Japanese: cut by character, two to a word.
        assert_eq!(
            cut_words(
                "\u{3042}\u{3044}\u{3046}\u{3048}\u{304a}\u{304b}\u{304d}\u{304f}\u{3051}\u{3053}\u{3055}\u{3057}\u{3059}",
                5
            ),
            "\u{3042}\u{3044}\u{3046}\u{3048}\u{304a}\u{304b}\u{304d}\u{304f}\u{3051}\u{3053}\u{2026}"
        );
    }
}

#[derive(Serialize)]
pub(crate) struct PageData<'a> {
    pub kind: &'static str,
    pub lang: &'a str,
    /// The page language's own name.
    pub language_name: String,
    /// The language switcher; empty when the site has one language.
    pub languages: Vec<LanguageLink>,
    pub dir: &'static str,
    pub description: &'a str,
    pub canonical: &'a str,
    /// `page.seo.title`, `og_type`, `image`, `published`, `alternates`, `json_ld`.
    pub seo: crate::seo::Seo,
}
