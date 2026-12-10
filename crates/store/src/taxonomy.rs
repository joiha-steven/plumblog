//! Tags and series (`tags`, `series`, `post_tags`).

use plumblog_model::{Result, SeriesId, TagId};

/// A row of `tags`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub id: TagId,
    pub slug: String,
    pub name: String,
    /// `Some` for a section (a tag flagged as one): its place among the sections, lowest first.
    /// `update_tag` never writes it; use [`TaxonomyStore::set_tag_section`] and
    /// [`TaxonomyStore::set_sections`].
    pub section_order: Option<i64>,
}

/// Most tags that can be sections at once (the site's menu and home sections stay short).
pub const MAX_SECTIONS: usize = 12;

/// A row of `series`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    pub id: SeriesId,
    pub slug: String,
    pub title: String,
    pub description: String,
}

/// Most ids [`TaxonomyStore::tags_by_ids`] reads in its one query (D1 binds at most 100 values).
pub const TAGS_BY_IDS_MAX: usize = 90;

/// The sidebar's most used tags, bounded so a huge site never reads every link per page view.
/// Candidates come from the [`TOP_TAG_WINDOW`] newest tag links (newest posts first); the
/// [`TOP_TAG_CANDIDATES`] seen most there are counted, each over its first
/// [`TAG_COUNT_CAP`] + 1 links; the [`TOP_TAGS`] with most posts are answered.
pub const TOP_TAGS: usize = 8;
/// Tags counted for [`TaxonomyStore::top_tags`].
pub const TOP_TAG_CANDIDATES: usize = 12;
/// Newest `post_tags` rows the candidates are picked from.
pub const TOP_TAG_WINDOW: usize = 200;
/// Links read per counted tag; a tag with more is `capped`.
pub const TAG_COUNT_CAP: i64 = 100;

/// A tag and how many posts (kind `post`, not trashed) carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagUse {
    pub tag: Tag,
    /// Counted over the tag's first [`TAG_COUNT_CAP`] + 1 links, then at most [`TAG_COUNT_CAP`].
    pub posts: i64,
    /// The tag has more than [`TAG_COUNT_CAP`] links: `posts` is a lower bound.
    pub capped: bool,
}

/// A position in the tag list: the stored `sort_key` and id of the last row of a page.
/// A key of `""` is a row an older Worker wrote before migration 0015 (not yet backfilled).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagCursor {
    pub sort_key: String,
    pub id: TagId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSeries {
    pub slug: String,
    pub title: String,
    pub description: String,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait TaxonomyStore {
    /// The id of the tag with `slug`, creating it with `name` if absent. An existing tag
    /// keeps its name. Writes `sort_key` = [`plumblog_model::sort_key::tag_sort_key`] of the name.
    async fn ensure_tag(&self, slug: &str, name: &str) -> Result<TagId>;
    /// `NotFound`; `Conflict` if another tag has the slug. Bumps the content version if a
    /// published post has the tag. Rewrites `sort_key` from the name. A new slug keeps the old
    /// tag pages working: one redirect per language with published posts (kind `post`) carrying
    /// the tag, `/<lang>/tag/<old>` -> `/<lang>/tag/<new>` (`created_at = now`), written in the
    /// same atomic step, chains and loops collapsed as `put_redirect` does. A rename that lands
    /// between the store's read of the old slug and its write is detected and the write
    /// retried (as an author rename); `Conflict` if that keeps happening.
    async fn update_tag(&self, tag: &Tag, now: i64) -> Result<()>;
    /// `update_tag` as if it had read `read_old` as the tag's slug before writing (a rename
    /// that lost a race). Returns the attempts made (2 after one lost race). Test builds only.
    #[cfg(any(test, feature = "test-seed"))]
    async fn update_tag_stale(&self, tag: &Tag, now: i64, read_old: &str) -> Result<u32> {
        let _ = (tag, now, read_old);
        Err(plumblog_model::Error::new(
            plumblog_model::ErrorCode::InvalidInput,
            "update_tag_stale is not supported by this store",
        ))
    }
    /// How many posts (kind `post`, not trashed) carry the tag: [`TagUse::posts`], exact.
    /// `NotFound`. 1 query, on `post_tags_tag`.
    async fn tag_usage(&self, id: TagId) -> Result<i64>;
    /// Moves every post of tag `from` to tag `into` (a post that had both keeps one link) and
    /// deletes `from`, in one atomic step: the moved posts' `version` + 1, the content version
    /// bumped if one of them is published, and one redirect per language `from` had published
    /// posts in, `/<lang>/tag/<from>` -> `/<lang>/tag/<into>`. `NotFound` for an unknown `from`;
    /// `InvalidInput` on `into` when it is `from` or unknown. A rename or delete of either tag
    /// that lands after the store's reads aborts the write and it is retried on fresh reads.
    async fn merge_tags(&self, from: TagId, into: TagId, now: i64) -> Result<()>;
    async fn find_tag(&self, slug: &str) -> Result<Option<Tag>>;
    /// Ordered by name, then id.
    async fn list_tags(&self) -> Result<Vec<Tag>>;
    /// `NotFound`. 1 query.
    async fn get_tag(&self, id: TagId) -> Result<Tag>;
    /// The tags with these ids that exist, in any order; 1 query (none for no ids), at most
    /// [`TAGS_BY_IDS_MAX`] ids (more are ignored: callers refuse more first).
    async fn tags_by_ids(&self, ids: &[TagId]) -> Result<Vec<Tag>>;
    /// Tags ordered by `(sort_key, id)` (display-name order, a total order; rows with an
    /// empty key first), starting strictly after `after`; at most `limit` (capped at
    /// [`crate::MAX_PAGE`]) and, when more follow, the cursor of the last row returned. The
    /// store looks one row past the page itself, so the cap never hides the answer.
    async fn tags_page(
        &self,
        after: Option<&TagCursor>,
        limit: u32,
    ) -> Result<(Vec<Tag>, Option<TagCursor>)>;
    /// [`TaxonomyStore::tags_page`] with each tag's post count (see [`TaxonomyStore::tag_posts`]
    /// for what it counts). Still 1 query.
    async fn tags_page_counted(
        &self,
        after: Option<&TagCursor>,
        limit: u32,
    ) -> Result<(Vec<(Tag, i64)>, Option<TagCursor>)>;
    /// Tags most used first, then `(sort_key, id)`, from row `offset` (an offset cursor: the
    /// order moves with the counters), at most `limit` (capped at [`crate::MAX_PAGE`]); the
    /// flag tells whether more follow. 1 query reading every tag and its counter rows
    /// (tags x languages), never posts.
    async fn tags_by_posts(&self, offset: u32, limit: u32) -> Result<(Vec<(Tag, i64)>, bool)>;
    /// Sets a tag's stored `sort_key` as given, as a Worker older than migration 0015 leaves
    /// it (`""`). Only for tests; never call it from a request.
    /// Exists only in test builds (feature `test-seed`); a store that does not override it refuses.
    #[cfg(any(test, feature = "test-seed"))]
    async fn put_tag_sort_key_raw(&self, id: TagId, sort_key: &str) -> Result<()> {
        let _ = (id, sort_key);
        Err(plumblog_model::Error::new(
            plumblog_model::ErrorCode::InvalidInput,
            "put_tag_sort_key_raw is not supported by this store",
        ))
    }
    /// At most [`TOP_TAGS`] tags with posts, most posts first (then name, id), and whether
    /// the site has tags beyond them. Bounded: see [`TOP_TAGS`]. 1 query.
    async fn top_tags(&self) -> Result<(Vec<TagUse>, bool)>;
    /// `NotFound`. Removes the tag from every post and bumps their `version` (an editor
    /// holding the old version must reload); bumps the content version if any of those
    /// posts is published, or if the tag was a section.
    async fn delete_tag(&self, id: TagId) -> Result<()>;
    /// The sections (tags with a `section_order`) ordered by `(section_order, id)`. 1 query,
    /// on `tags_section`.
    async fn list_sections(&self) -> Result<Vec<Tag>>;
    /// Flags (`on`: appended after the last section) or unflags (the other orders stay) a
    /// tag. `NotFound`; `SectionLimit` when it would be the [`MAX_SECTIONS`] + 1st, checked in
    /// the same write. Already in the wanted state: nothing is written. A change bumps the
    /// content version, even for a tag with no published post, in the same atomic step.
    async fn set_tag_section(&self, id: TagId, on: bool) -> Result<()>;
    /// Makes exactly these tags the sections, in this order (orders 1, 2, ...), and clears
    /// every other. `InvalidInput` on a repeated id; `NotFound` on an unknown id;
    /// `SectionLimit` over [`MAX_SECTIONS`]. All or nothing. Same order and flags as now:
    /// nothing is written; else the content version is bumped in the same step.
    async fn set_sections(&self, ids: &[TagId]) -> Result<()>;

    /// `Conflict` on a duplicate slug.
    async fn create_series(&self, series: NewSeries) -> Result<SeriesId>;
    /// `NotFound`; `Conflict` if another series has the slug. Bumps the content version if
    /// a published post is in the series. A new slug writes redirects as
    /// [`TaxonomyStore::update_tag`] does, `/<lang>/series/<old>` -> `/<lang>/series/<new>`.
    async fn update_series(&self, series: &Series, now: i64) -> Result<()>;
    /// As [`TaxonomyStore::update_tag_stale`], for series. Test builds only.
    #[cfg(any(test, feature = "test-seed"))]
    async fn update_series_stale(&self, series: &Series, now: i64, read_old: &str) -> Result<u32> {
        let _ = (series, now, read_old);
        Err(plumblog_model::Error::new(
            plumblog_model::ErrorCode::InvalidInput,
            "update_series_stale is not supported by this store",
        ))
    }
    /// How many posts (kind `post`, not trashed) are in the series. `NotFound`. 1 query, on
    /// `posts_series`.
    async fn series_usage(&self, id: SeriesId) -> Result<i64>;
    /// As [`TaxonomyStore::merge_tags`], for series: the posts of `from` join `into` after its
    /// last position (`series_position` = the highest of `into`, or 0, + 1, 2, ...), in their
    /// reading order in `from` (position, then publication date, then id; empty first).
    async fn merge_series(&self, from: SeriesId, into: SeriesId, now: i64) -> Result<()>;
    async fn find_series(&self, slug: &str) -> Result<Option<Series>>;
    /// Ordered by title, then id.
    async fn list_series(&self) -> Result<Vec<Series>>;
    /// `NotFound`. 1 query.
    async fn get_series(&self, id: SeriesId) -> Result<Series>;
    /// As [`TaxonomyStore::tags_page`], for series.
    async fn series_page(&self, after: Option<&str>, limit: u32) -> Result<(Vec<Series>, bool)>;
    /// [`TaxonomyStore::series_page`] with each series' post count: the published listed
    /// posts (kind `post`) summed over languages, as readers see them (the counter table of
    /// migration 0016; no row is 0). Still 1 query.
    async fn series_page_counted(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<(Vec<(Series, i64)>, bool)>;
    /// As [`TaxonomyStore::tags_by_posts`] for series; ties by slug.
    async fn series_by_posts(&self, offset: u32, limit: u32) -> Result<(Vec<(Series, i64)>, bool)>;
    /// `NotFound`. Its posts get `series_id` and `series_position` = `None` and their
    /// `version` + 1 (an editor holding the old version must reload); bumps the content
    /// version if any of them is published.
    async fn delete_series(&self, id: SeriesId) -> Result<()>;
}
