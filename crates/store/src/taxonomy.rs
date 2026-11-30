//! Tags and series (`tags`, `series`, `post_tags`).

use plumblog_model::{Result, SeriesId, TagId};

/// A row of `tags`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub id: TagId,
    pub slug: String,
    pub name: String,
}

/// A row of `series`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    pub id: SeriesId,
    pub slug: String,
    pub title: String,
    pub description: String,
}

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
    /// published post has the tag. Rewrites `sort_key` from the name.
    async fn update_tag(&self, tag: &Tag) -> Result<()>;
    async fn find_tag(&self, slug: &str) -> Result<Option<Tag>>;
    /// Ordered by name, then id.
    async fn list_tags(&self) -> Result<Vec<Tag>>;
    /// `NotFound`. 1 query.
    async fn get_tag(&self, id: TagId) -> Result<Tag>;
    /// Tags ordered by `(sort_key, id)` (display-name order, a total order; rows with an
    /// empty key first), starting strictly after `after`; at most `limit` (capped at
    /// [`crate::MAX_PAGE`]) and, when more follow, the cursor of the last row returned. The
    /// store looks one row past the page itself, so the cap never hides the answer.
    async fn tags_page(
        &self,
        after: Option<&TagCursor>,
        limit: u32,
    ) -> Result<(Vec<Tag>, Option<TagCursor>)>;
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
    /// posts is published.
    async fn delete_tag(&self, id: TagId) -> Result<()>;

    /// `Conflict` on a duplicate slug.
    async fn create_series(&self, series: NewSeries) -> Result<SeriesId>;
    /// `NotFound`; `Conflict` if another series has the slug. Bumps the content version if
    /// a published post is in the series.
    async fn update_series(&self, series: &Series) -> Result<()>;
    async fn find_series(&self, slug: &str) -> Result<Option<Series>>;
    /// Ordered by title, then id.
    async fn list_series(&self) -> Result<Vec<Series>>;
    /// `NotFound`. 1 query.
    async fn get_series(&self, id: SeriesId) -> Result<Series>;
    /// As [`TaxonomyStore::tags_page`], for series.
    async fn series_page(&self, after: Option<&str>, limit: u32) -> Result<(Vec<Series>, bool)>;
    /// `NotFound`. Its posts get `series_id` and `series_position` = `None` and their
    /// `version` + 1 (an editor holding the old version must reload); bumps the content
    /// version if any of them is published.
    async fn delete_series(&self, id: SeriesId) -> Result<()>;
}
