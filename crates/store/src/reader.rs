//! Reads for the public site: published posts only, shaped for reader pages.
//!
//! Paging here is LIMIT/OFFSET, the one exception to "lists page by keyset": reader pages
//! are numbered (`/page/N`) and each is computed once per content version, then cached.
//! Admin and API lists stay keyset. The guards that keep OFFSET cheap are in
//! [`ReaderStore::reader_posts`].

use plumblog_model::zone::Zone;
use plumblog_model::{MediaId, PostId, Result, SeriesId, TagId, UserId};

use crate::{Media, Post, PostSummary};

/// Largest OFFSET a reader listing runs, whatever the count says: a crawler asking for
/// `/page/9999999` gets an empty page after one count, never a deep scan.
pub const READER_MAX_OFFSET: u32 = 10_000;

/// Most rows [`ReaderStore::reader_sitemap`] returns: the sitemap protocol's limit for one
/// file (50,000) plus one, so a caller reading the limit plus one can tell a cut list from one
/// that is exactly full.
pub const READER_SITEMAP_MAX: u32 = 50_001;

/// Which published posts (kind `post`) a reader listing covers, and in which order.
///
/// `Home`, `Tag`, `Series` and `Author` list translation groups, not rows: each group once,
/// by its representative for the listing's language `X`. The filter (tag, series, author)
/// and the order (pinned, date, series position) are the representative's, and so is the
/// count. `Lang` (feeds, llms.txt) stays strictly one language, and `Year` lists every row.
///
/// Representative: the group's candidates are its published rows of kind `post` (for
/// search, `PostStore::search`, published posts and pages), in any language: a post in a
/// language the site does not list is still served at `/<lang>/<slug>`, so it can stand for
/// its group. The representative is the candidate in `X` when there is one (a group has one
/// row per language), else the group's ORIGINAL: the candidate with the smallest id, i.e.
/// the first written. Not the row with `id = translation_group`: that first post may be
/// unpublished or deleted. So every group with a candidate has exactly one representative
/// in each language, and a fallback keeps its own `lang` (and so its own URL). The memory
/// store states the rule directly; for listings D1 keeps its answer per site language in
/// migration 0019's tables (search probes each hit's group, `reader_sql::search`). A
/// listing's `X` must be a site language (`site_lang` or one of `site_languages`): the reader
/// asks for no other (those pages are 404s), and D1 lists nothing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReaderFilter<'a> {
    /// The home page of a language: each group once, pinned first, then by date. Pinning is
    /// a home page feature.
    Home(&'a str),
    /// A language's tag page: groups whose representative has the tag, by date only, like
    /// every filter below.
    Tag(TagId, &'a str),
    /// A language's series page, in reading order: `series_position` ASC, then
    /// `published_at` ASC, then id ASC (a post without a position first, as SQLite sorts NULL).
    Series(SeriesId, &'a str),
    /// A language's author page, by date only (disabled authors included).
    Author(UserId, &'a str),
    /// Calendar year in the zone: `published_at` from local Jan 1 00:00:00.000 up to the next
    /// Jan 1. Years outside 1..=9999 match nothing.
    Year(i32, Zone),
    /// One language (feeds, llms.txt).
    Lang(&'a str),
    /// Newest first, no pinning: each group once, by its representative for the language (the
    /// rule above), whatever the representative's own language. What feeds and `llms.txt` list
    /// while `multilang` is off, where the main language's listing is every group once. The
    /// total is the home listing's.
    Reps(&'a str),
    /// [`ReaderFilter::Year`] keeping only the representatives for the language, as `Reps`
    /// does for the whole site: the archive of a site in one language. The total is the count
    /// of those.
    YearReps(i32, &'a str, Zone),
    /// The strict listings of `multilang` = `by_lang` (decision 2026-12-05-by-lang-strict):
    /// only posts written in the language, no fallback rows, each at its own URL. Same order
    /// as the grouped filter of the same name; `total` and `in_lang` are both the count of
    /// posts written in the language, and 0 makes a tag, series or author page a 404.
    NativeHome(&'a str),
    NativeTag(TagId, &'a str),
    NativeSeries(SeriesId, &'a str),
    NativeAuthor(UserId, &'a str),
    /// Calendar year in the zone, posts written in the language: the `by_lang` archive.
    NativeYear(i32, &'a str, Zone),
}

/// The most tags of a post that [`ReaderStore::reader_related`] looks at (the post's first
/// `RELATED_TAGS` in its order), and the most posts it takes from each (the `RELATED_PER_TAG` last
/// created): a bound on the rows read, however many posts share a tag.
pub const RELATED_TAGS: usize = 5;
pub const RELATED_PER_TAG: usize = 40;

/// A tag as the reader shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderTag {
    pub slug: String,
    pub name: String,
}

/// An author as a reader sees one: the public fields of a user, never login, role or state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderAuthor {
    pub id: UserId,
    pub slug: String,
    pub display_name: String,
}

/// A tag or series page of one language, for the sitemap: its URL slug, visible name and the
/// language it has published posts in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderTaxonPage {
    pub slug: String,
    pub name: String,
    pub lang: String,
}

/// A listing row: the post without bodies, its tags in the post's order (as
/// `post.tag_ids`), and its cover (`None` without one), read in the same query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderRow {
    pub post: PostSummary,
    pub tags: Vec<ReaderTag>,
    pub cover: Option<ReaderCover>,
    /// Read with the row (a join on the user's primary key, no query of its own), so a list
    /// can print a byline; `None` for a user that no longer exists.
    pub author: Option<ReaderAuthor>,
}

/// One page of a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderPage {
    /// Every published post the filter matches, not only this page.
    pub total: u64,
    /// For `Tag`, `Series` and `Author`: of `total`, the rows in the listing's own language
    /// (the others stand for a group with no post there); 0 means no post of that language
    /// matches, so the page is a 404 there. Equal to `total` for the other filters: a home is
    /// never a 404 for that, and `Lang` and `Year` have no fallback rows.
    pub in_lang: u64,
    pub rows: Vec<ReaderRow>,
}

/// The series a post belongs to, as its page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderSeries {
    pub slug: String,
    pub title: String,
}

/// The cover media of a post page: what the head and the cover figure need, read in the
/// post's own query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderCover {
    pub id: MediaId,
    pub r2_key: String,
    pub width: i64,
    pub height: i64,
    /// `""` = no description.
    pub alt: String,
    /// JSON the store never parses.
    pub variants_json: String,
    /// The original's type.
    pub mime: String,
    pub bytes: i64,
}

/// A published post or page with its tags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderPost {
    pub post: Post,
    /// In the post's order: the first is its primary section.
    pub tags: Vec<ReaderTag>,
    /// Filled by `reader_post` only (the post page); `None` in feeds, which do not show it.
    pub series: Option<ReaderSeries>,
    /// Filled by `reader_post` only, like `series`.
    pub author: Option<ReaderAuthor>,
    /// `None` without a cover, and in feeds (they do not read it).
    pub cover: Option<ReaderCover>,
}

/// Enough of a post to link to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderLink {
    pub lang: String,
    pub slug: String,
    pub title: String,
}

/// One sitemap entry: a published post or page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderSitemapRow {
    pub id: PostId,
    pub lang: String,
    pub slug: String,
    /// Unix ms.
    pub updated_at: i64,
    /// Rows sharing it are translations of each other.
    pub translation_group: PostId,
    /// A static page (kind `page`), not a post.
    pub is_page: bool,
}

/// A tag or series with the number of published posts (kind `post`) it has in one language,
/// for the index pages. `description` is empty for a tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderTaxonCount {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub count: u64,
}

/// A UTC year with the number of published posts (kind `post`) in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderYearCount {
    pub year: i32,
    pub count: u64,
}

/// Which index pages have content for one language. `archive`: the language has a listed post
/// of its own (`by_lang` has one archive per language; `reader_settings` while `multilang` is off
/// answers for the site's single archive: any listed post).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderIndexPresence {
    pub lang: String,
    pub tags: bool,
    pub series: bool,
    pub archive: bool,
    pub taken: ReaderSlugsTaken,
}

/// Whether a published post or page is stored at `/<lang>/tag` (`/<lang>/series`, `/<lang>/archive`): the page
/// serves it before any index, so a link to the index would show the post.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReaderSlugsTaken {
    pub tag: bool,
    pub series: bool,
    pub archive: bool,
}

/// A post related to another by shared tags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderRelated {
    pub lang: String,
    pub slug: String,
    pub title: String,
    /// Unix ms.
    pub published_at: i64,
}

/// The posts around one post in date order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderNeighbours {
    /// Published just before it.
    pub older: Option<ReaderLink>,
    /// Published just after it.
    pub newer: Option<ReaderLink>,
}

/// `[start, end)` of `year` in Unix ms (UTC), or `None` outside 1..=9999.
#[must_use]
pub fn year_bounds(year: i32) -> Option<(i64, i64)> {
    if !(1..=9999).contains(&year) {
        return None;
    }
    let jan1 = |y: i64| {
        let p = y - 1;
        (p * 365 + p.div_euclid(4) - p.div_euclid(100) + p.div_euclid(400) - 719_162) * 86_400_000
    };
    Some((jan1(i64::from(year)), jan1(i64::from(year) + 1)))
}

/// `[start, end)` of `year` in Unix ms as `zone` counts it (local Jan 1 to the next), or
/// `None` outside 1..=9999. [`year_bounds`] for UTC.
#[must_use]
pub fn year_bounds_in(year: i32, zone: Zone) -> Option<(i64, i64)> {
    if !(1..=9999).contains(&year) {
        return None;
    }
    Some((
        zone.year_start(year) * 1000,
        zone.year_start(year + 1) * 1000,
    ))
}

/// The year of a Unix ms time as `zone` counts it.
#[must_use]
pub fn year_of_in(ms: i64, zone: Zone) -> i64 {
    i64::from(zone.civil(ms.div_euclid(1000)).0)
}

/// The UTC year of a Unix ms time (proleptic Gregorian).
#[must_use]
pub fn year_of(ms: i64) -> i64 {
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let month = (5 * doy + 2) / 153;
    yoe + era * 400 + i64::from(month >= 10)
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait ReaderStore {
    /// Published posts of kind `post` matching `filter`, `published_at` DESC, id DESC; for
    /// [`ReaderFilter::Home`] pinned posts come first. `limit` is capped at `MAX_PAGE`.
    ///
    /// Guard: the count runs first (1 query). When `offset` is at or past the count, or at
    /// or past [`READER_MAX_OFFSET`], no rows are read and the page is empty with the true
    /// total, so a caller answers `/page/N` beyond the last page after one cheap count and
    /// never makes the store skip rows. Otherwise the rows are a 2nd query.
    async fn reader_posts(
        &self,
        filter: ReaderFilter<'_>,
        offset: u32,
        limit: u32,
    ) -> Result<ReaderPage>;
    /// The published post or page at `/<lang>/<slug>` with its tags and author; `None` for any
    /// other status. 1 query.
    async fn reader_post(&self, lang: &str, slug: &str) -> Result<Option<ReaderPost>>;
    /// The media rows a post body uses (`post_media`), by id. 1 query.
    async fn reader_post_media(&self, post: PostId) -> Result<Vec<Media>>;
    /// Published posts and pages of a translation group, ordered by lang. 1 query.
    async fn reader_translations(&self, group: PostId) -> Result<Vec<ReaderLink>>;
    /// Every published version of each of `posts`' translation groups, itself included, as
    /// `(post, version)` by post then lang: what a list's language labels show and what a menu
    /// page links. A post that is not itself published gets none (a menu page taken down is
    /// left out, even while a translation lives). Nothing for an empty `posts` and no query.
    /// 1 query, by `posts_group_lang`.
    async fn reader_versions(&self, posts: &[PostId]) -> Result<Vec<(PostId, ReaderLink)>>;
    /// The published posts (kind `post`, same language) just before and after `post` by
    /// (`published_at`, id). Pinned posts are not special here: neighbours follow date only.
    /// Both `None` if `post` is not a published post. 1 query.
    async fn reader_neighbours(&self, post: PostId) -> Result<ReaderNeighbours>;
    /// Years in `zone` with a published post (kind `post`), newest first. 1 query. A single
    /// offset (`Zone::year_offset`) groups them, so a post within hours of New Year under an
    /// older rule of the zone may count to the neighbouring year.
    async fn reader_years(&self, zone: Zone) -> Result<Vec<i32>>;
    /// As [`ReaderStore::reader_years`], only years of a post that represents its group for
    /// `main` (see [`ReaderStore::reader_post_rep`]). 1 query.
    async fn reader_years_reps(&self, main: &str, zone: Zone) -> Result<Vec<i32>>;
    /// As [`ReaderStore::reader_neighbours`] among the representatives for `main`, whatever the
    /// languages of `post` and of its neighbours: what a site in one language links. 1 query.
    async fn reader_neighbours_reps(&self, post: PostId, main: &str) -> Result<ReaderNeighbours>;
    /// Every (tag, language) among `langs` with a published post (kind `post`): the tag pages
    /// that exist. Ordered by name, tag id, then the order of `langs`. 1 query; none for an
    /// empty list.
    async fn reader_tag_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>>;
    /// As [`ReaderStore::reader_tag_pages`] for series (`name` is the title), ordered by
    /// title, series id, then the order of `langs`.
    async fn reader_series_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>>;
    /// The author with page slug `slug`, whatever their state; `None` if there is none.
    /// 1 query.
    async fn reader_author(&self, slug: &str) -> Result<Option<ReaderAuthor>>;
    /// Every (user, language) among `langs` with a published post (kind `post`): the author
    /// pages that exist. `slug` is the page slug and `name` the display name; ordered by slug,
    /// user id, then the order of `langs`. 1 query; none for an empty list.
    async fn reader_author_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>>;
    /// The `langs` in which the author has a published post (kind `post`), in the order
    /// given. 1 query; none for an empty list.
    async fn reader_author_langs(&self, author: UserId, langs: &[String]) -> Result<Vec<String>>;
    /// The `langs` in which tag `tag` has a published post (kind `post`), in the order given.
    /// 1 query; none for an empty list.
    async fn reader_tag_langs(&self, tag: TagId, langs: &[String]) -> Result<Vec<String>>;
    /// As [`ReaderStore::reader_tag_langs`] for a series.
    async fn reader_series_langs(&self, series: SeriesId, langs: &[String]) -> Result<Vec<String>>;
    /// The newest published posts of kind `post` in one language with their bodies: what a
    /// feed needs. `published_at` DESC, id DESC; `limit` is capped at `MAX_PAGE`. 1 query.
    async fn reader_feed(&self, lang: &str, limit: u32) -> Result<Vec<ReaderPost>>;
    /// Every published post and page, newest first (`published_at` DESC, id DESC), at most
    /// `limit` capped at [`READER_SITEMAP_MAX`]: the sitemap in one query, without bodies.
    async fn reader_sitemap(&self, limit: u32) -> Result<Vec<ReaderSitemapRow>>;
    /// Whether a published post or page exists at `/<lang>/<slug>`, nothing else read.
    /// 1 query.
    async fn reader_post_exists(&self, lang: &str, slug: &str) -> Result<bool>;
    /// The post or page standing at `/<slug>` while `multilang` is off, `main` being the site
    /// language: the published row in `main` with that slug, else a row in another language
    /// with that slug that represents its group (the group has no published row of its kind
    /// in `main` and this is the smallest id of them, as the listing rule says). Pages follow
    /// the rule among pages, posts among posts. 1 query, by `posts_lang_slug` once per
    /// language (never a scan).
    async fn reader_post_rep(&self, main: &str, slug: &str) -> Result<Option<ReaderPost>>;
    /// The link of the representative (as [`ReaderStore::reader_post_rep`]) of the group of the
    /// published post or page at `/<lang>/<slug>`; `None` when there is none there. 1 query.
    async fn reader_rep_link(
        &self,
        main: &str,
        lang: &str,
        slug: &str,
    ) -> Result<Option<ReaderLink>>;
    /// As [`ReaderStore::reader_feed`] for the representatives for `main` ([`ReaderFilter::Reps`]):
    /// the newest groups once each, with bodies. 1 query.
    async fn reader_feed_reps(&self, main: &str, limit: u32) -> Result<Vec<ReaderPost>>;
    /// The `langs` that have at least one published post (kind `post`), in the order given:
    /// one `EXISTS` per language in a single statement, each stopping at its first row.
    /// 1 query; none for an empty list.
    async fn reader_langs_with_posts(&self, langs: &[String]) -> Result<Vec<String>>;
    /// The tags of `lang`'s `/tag` page: those with a published post (kind `post`) written in
    /// `lang` (so their tag page is no 404), each with the number of entries its tag page
    /// lists (the [`ReaderFilter::Tag`] total, fallbacks in other languages included). The
    /// `limit` with most entries, then the older tag; the page sorts them by name. 1 query,
    /// reading at most `limit` counter rows (D1: migration 0019's `listing_counts`).
    async fn reader_tag_counts(&self, lang: &str, limit: u32) -> Result<Vec<ReaderTaxonCount>>;
    /// The tags among `ids` whose `/tag/<slug>` page in `lang` is no 404: a post written in
    /// `lang` (`reps`, a site in one language: any entry of the language's listing, as
    /// [`ReaderStore::reader_tag_counts_reps`]); a deleted id is absent. Unordered, each with
    /// its id. 1 query reading one counter row per id by primary key (none for no ids).
    async fn reader_menu_tags(
        &self,
        lang: &str,
        ids: &[TagId],
        reps: bool,
    ) -> Result<Vec<(TagId, ReaderTag)>>;
    /// As [`ReaderStore::reader_tag_counts`] for series (`name` is the title).
    async fn reader_series_counts(&self, lang: &str, limit: u32) -> Result<Vec<ReaderTaxonCount>>;
    /// The tag, series and author pages of a site in one language (`multilang` off): every one
    /// whose listing for `main` ([`ReaderFilter::Tag`] and the like) has an entry, however the
    /// entry's own language reads, so a tag used only by an original written elsewhere has a
    /// page. `lang` of each row is `main`. Ordered as the `langs` forms. 1 query each.
    async fn reader_tag_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>>;
    /// As [`ReaderStore::reader_tag_pages_reps`] for series.
    async fn reader_series_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>>;
    /// As [`ReaderStore::reader_tag_pages_reps`] for authors.
    async fn reader_author_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>>;
    /// As [`ReaderStore::reader_tag_counts`] for `main`, listing every tag whose page has an
    /// entry (see [`ReaderStore::reader_tag_pages_reps`]). 1 query: the language's counter rows
    /// by primary key, sorted (a few rows per tag, never per post).
    async fn reader_tag_counts_reps(&self, main: &str, limit: u32)
    -> Result<Vec<ReaderTaxonCount>>;
    /// As [`ReaderStore::reader_tag_counts_reps`] for series.
    async fn reader_series_counts_reps(
        &self,
        main: &str,
        limit: u32,
    ) -> Result<Vec<ReaderTaxonCount>>;
    /// Years in `zone` with a published post (kind `post`, any language), newest first, with
    /// the post count. 1 query.
    async fn reader_year_counts(&self, zone: Zone) -> Result<Vec<ReaderYearCount>>;
    /// As [`ReaderStore::reader_year_counts`], counting only the representatives for `main`.
    /// 1 query.
    async fn reader_year_counts_reps(&self, main: &str, zone: Zone)
    -> Result<Vec<ReaderYearCount>>;
    /// As [`ReaderStore::reader_year_counts`] for the posts written in `lang`: the `by_lang`
    /// archive of one language. 1 query.
    async fn reader_year_counts_native(
        &self,
        lang: &str,
        zone: Zone,
    ) -> Result<Vec<ReaderYearCount>>;
    /// The years of [`ReaderStore::reader_year_counts_native`], newest first.
    async fn reader_years_native(&self, lang: &str, zone: Zone) -> Result<Vec<i32>> {
        Ok(self
            .reader_year_counts_native(lang, zone)
            .await?
            .into_iter()
            .map(|y| y.year)
            .collect())
    }
    /// For each of `langs` (in the order given): whether it has a published post with a tag,
    /// one in a series (exact, however old the post), and whether the site has any published
    /// post at all. 1 query; none for an empty list.
    async fn reader_index_presence(&self, langs: &[String]) -> Result<Vec<ReaderIndexPresence>>;
    /// Every setting (as `SettingsStore::all_settings`) and the index presence of `lang`, in
    /// one statement: every reader page reads the settings, so its footer links cost no query.
    /// `lang` `None` is the site's default language (`site_lang`, else `en`); the answer's
    /// `lang` says which. 1 query.
    async fn reader_settings(
        &self,
        lang: Option<&str>,
    ) -> Result<(Vec<(String, String)>, ReaderIndexPresence)>;
    /// Up to `limit` published posts (kind `post`) in the language of post `post` that share
    /// a tag with it, never the post or its translations: most shared tags first, then
    /// newest (`published_at` DESC, id DESC). Empty when `post` is not a published post.
    /// Bounded: only the post's first [`RELATED_TAGS`] tags (in its order) count, and from each only
    /// its [`RELATED_PER_TAG`] last created posts (highest id) are candidates, so a tag on
    /// thousands of posts costs the same as one on forty. 1 query.
    async fn reader_related(&self, post: PostId, limit: u32) -> Result<Vec<ReaderRelated>>;
    /// As [`ReaderStore::reader_related`] over the representatives for `main` (whatever their
    /// language, never `post`'s own group): what a site in one language links. 1 query.
    async fn reader_related_reps(
        &self,
        post: PostId,
        main: &str,
        limit: u32,
    ) -> Result<Vec<ReaderRelated>>;
}

#[cfg(test)]
mod tests {
    use super::{year_bounds, year_of};

    #[test]
    fn year_bounds_known_values() {
        assert_eq!(year_bounds(1970), Some((0, 31_536_000_000)));
        assert_eq!(year_bounds(2000).map(|b| b.0), Some(946_684_800_000));
        // 2024 is a leap year: 366 days.
        assert_eq!(year_bounds(2024).map(|b| b.1 - b.0), Some(366 * 86_400_000));
        assert_eq!(year_bounds(0), None);
        assert_eq!(year_bounds(10_000), None);
    }

    #[test]
    fn year_of_agrees_with_bounds_at_the_edges() {
        for y in [1, 1969, 1970, 2000, 2024, 2100, 9999] {
            let (a, b) = year_bounds(y).unwrap();
            assert_eq!(year_of(a), i64::from(y));
            assert_eq!(year_of(a - 1), i64::from(y) - 1);
            assert_eq!(year_of(b - 1), i64::from(y));
        }
    }
}
