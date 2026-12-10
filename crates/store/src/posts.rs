//! Posts and pages, their revisions, and reader search (`posts`, `post_tags`, `revisions`,
//! `posts_fts`).

use plumblog_model::{MediaId, PostId, Result, RevisionId, SeriesId, TagId, UserId, stable_codes};

stable_codes! {
    /// Stored in `posts.kind`.
    pub enum PostKind {
        Post => "post",
        Page => "page",
    }
}

stable_codes! {
    /// Stored in `posts.status` and `posts.trashed_from`.
    pub enum PostStatus {
        Draft => "draft",
        Scheduled => "scheduled",
        Published => "published",
        Trashed => "trashed",
    }
}

/// A row of `posts` with its tags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Post {
    pub id: PostId,
    pub kind: PostKind,
    /// Id of the first post of the group; translations share it.
    pub translation_group: PostId,
    pub lang: String,
    pub slug: String,
    pub status: PostStatus,
    /// Status to restore to; `Some` exactly when `status` is `Trashed`.
    pub trashed_from: Option<PostStatus>,
    /// Set for scheduled and published posts.
    pub published_at: Option<i64>,
    pub author_id: UserId,
    pub title: String,
    pub markdown: String,
    pub html: String,
    pub toc_json: String,
    pub excerpt: String,
    /// `Some(true)`: computed from the Markdown, follows it; `Some(false)`: written, kept until
    /// replaced; `None`: unknown (a row from before migration 0017, or one an older Worker
    /// wrote), decided on its next update or by `blog` on deploy.
    pub excerpt_auto: Option<bool>,
    pub word_count: i64,
    pub reading_minutes: i64,
    pub pinned: bool,
    pub comments_enabled: bool,
    pub cover_media_id: Option<MediaId>,
    pub series_id: Option<SeriesId>,
    pub series_position: Option<i64>,
    /// The words the writer aims for (1 to [`MAX_WORD_GOAL`]); `None`: no goal. No reader page or feed shows it.
    pub word_goal: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Optimistic lock: 1 on insert, +1 on every save, trash, restore, scheduled publish and
    /// removal from a deleted series or tag.
    pub version: i64,
    /// In the writer's order, no duplicates: the first is the post's primary section.
    pub tag_ids: Vec<TagId>,
}

/// A post without its bodies (`markdown`, `html`, `toc_json`): list pages never load them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostSummary {
    pub id: PostId,
    pub kind: PostKind,
    pub translation_group: PostId,
    pub lang: String,
    pub slug: String,
    pub status: PostStatus,
    pub trashed_from: Option<PostStatus>,
    pub published_at: Option<i64>,
    pub author_id: UserId,
    pub title: String,
    pub excerpt: String,
    /// As [`Post::excerpt_auto`].
    pub excerpt_auto: Option<bool>,
    pub word_count: i64,
    pub reading_minutes: i64,
    pub pinned: bool,
    pub comments_enabled: bool,
    pub cover_media_id: Option<MediaId>,
    pub series_id: Option<SeriesId>,
    pub series_position: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub version: i64,
    /// As [`Post::tag_ids`].
    pub tag_ids: Vec<TagId>,
}

/// One version of a translation group, as a list row names its other languages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupLang {
    pub group: PostId,
    pub id: PostId,
    pub lang: String,
    pub status: PostStatus,
}

impl From<&Post> for PostSummary {
    fn from(p: &Post) -> Self {
        Self {
            id: p.id,
            kind: p.kind,
            translation_group: p.translation_group,
            lang: p.lang.clone(),
            slug: p.slug.clone(),
            status: p.status,
            trashed_from: p.trashed_from,
            published_at: p.published_at,
            author_id: p.author_id,
            title: p.title.clone(),
            excerpt: p.excerpt.clone(),
            excerpt_auto: p.excerpt_auto,
            word_count: p.word_count,
            reading_minutes: p.reading_minutes,
            pinned: p.pinned,
            comments_enabled: p.comments_enabled,
            cover_media_id: p.cover_media_id,
            series_id: p.series_id,
            series_position: p.series_position,
            created_at: p.created_at,
            updated_at: p.updated_at,
            version: p.version,
            tag_ids: p.tag_ids.clone(),
        }
    }
}

/// A snapshot of the saved title and Markdown, kept with the save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewRevision {
    pub author_id: Option<UserId>,
    pub created_at: i64,
}

/// A row of `revisions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub id: RevisionId,
    pub post_id: PostId,
    /// `None` once the author is deleted.
    pub author_id: Option<UserId>,
    pub title: String,
    pub markdown: String,
    pub created_at: i64,
}

/// Insert (`id: None`) or full update (`id: Some`) of a post.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavePost {
    pub id: Option<PostId>,
    /// The `version` the editor started from: required on update, `None` on insert
    /// (else `InvalidInput`). A stale version is `Conflict`, so a save never overwrites
    /// changes it did not see.
    pub expected_version: Option<i64>,
    /// Insert only: join this existing group (a translation); `None` starts a new group.
    /// Ignored on update: the group never changes.
    pub translation_group: Option<PostId>,
    pub kind: PostKind,
    pub lang: String,
    pub slug: String,
    /// Never `Trashed` (use `trash_post`).
    pub status: PostStatus,
    /// Required for scheduled and published.
    pub published_at: Option<i64>,
    pub author_id: UserId,
    pub title: String,
    pub markdown: String,
    pub html: String,
    pub toc_json: String,
    pub excerpt: String,
    /// As [`Post::excerpt_auto`]; `None` writes unknown (an update that did not need to decide).
    pub excerpt_auto: Option<bool>,
    pub word_count: i64,
    pub reading_minutes: i64,
    pub pinned: bool,
    pub comments_enabled: bool,
    pub cover_media_id: Option<MediaId>,
    pub series_id: Option<SeriesId>,
    pub series_position: Option<i64>,
    pub word_goal: Option<i64>,
    /// Replaces the post's tags, in this order (the first is the primary section); a duplicate
    /// is dropped, its first occurrence kept ([`ordered_tag_ids`]).
    pub tag_ids: Vec<TagId>,
    /// Media used in the body, extracted by the caller from the rendered post (the store
    /// never parses HTML). Replaces the post's media rows; duplicates are ignored.
    pub media_ids: Vec<MediaId>,
    /// Plain text for search; indexed after `search::fold`.
    pub search_text: String,
    /// `Some` keeps a revision of the new title and Markdown.
    pub revision: Option<NewRevision>,
    /// Insert only, ignored on update: the client's request id ([`valid_client_id`]). An
    /// insert repeating the `(author_id, client_id)` of a stored post writes nothing and
    /// returns that post's id, so a create retried after a lost answer makes one post.
    pub client_id: Option<String>,
    pub now: i64,
}

/// What a save did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saved {
    pub id: PostId,
    /// False when nothing was written: a repeated client id (this request did not insert the
    /// post) or a stale update the row already matches.
    pub wrote: bool,
}

/// Longest client request id.
pub const MAX_CLIENT_ID: usize = 64;

/// Largest word goal a post can have.
pub const MAX_WORD_GOAL: i64 = 1_000_000;

/// A client request id is 1-64 of `A-Z a-z 0-9 - _` (a UUID fits).
#[must_use]
pub fn valid_client_id(v: &str) -> bool {
    (1..=MAX_CLIENT_ID).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `ids` without duplicates, each kept at its first occurrence: the order a post stores.
#[must_use]
pub fn ordered_tag_ids(ids: &[TagId]) -> Vec<TagId> {
    let mut out: Vec<TagId> = Vec::with_capacity(ids.len());
    for id in ids {
        if !out.contains(id) {
            out.push(*id);
        }
    }
    out
}

impl SavePost {
    /// True when `stored` already holds every column this update would write: kind, address,
    /// status, `published_at`, author, title, Markdown, rendering (html, toc, excerpt and whether it is automatic, counts),
    /// flags, cover, series and the tag set. Body media and search text follow from the html.
    /// Exact comparison: an update from a stale version that matches is a save that already
    /// happened (its answer was lost), not another writer's change.
    #[must_use]
    pub fn matches(&self, stored: &Post) -> bool {
        // Order matters: a reorder changes the primary section.
        let tags = ordered_tag_ids(&self.tag_ids);
        self.kind == stored.kind
            && self.lang == stored.lang
            && self.slug == stored.slug
            && self.status == stored.status
            && self.published_at == stored.published_at
            && self.author_id == stored.author_id
            && self.title == stored.title
            && self.markdown == stored.markdown
            && self.html == stored.html
            && self.toc_json == stored.toc_json
            && self.excerpt == stored.excerpt
            && self.excerpt_auto == stored.excerpt_auto
            && self.word_count == stored.word_count
            && self.reading_minutes == stored.reading_minutes
            && self.pinned == stored.pinned
            && self.comments_enabled == stored.comments_enabled
            && self.cover_media_id == stored.cover_media_id
            && self.series_id == stored.series_id
            && self.series_position == stored.series_position
            && self.word_goal == stored.word_goal
            && tags == stored.tag_ids
    }
}

/// Sort order of [`PostQuery`]; also says what [`PostCursor::key`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostOrder {
    /// `published_at` DESC, id DESC; posts without `published_at` are excluded.
    PublishedDesc,
    /// `updated_at` DESC, id DESC.
    UpdatedDesc,
    /// `series_position` ASC with NULLs last, id ASC.
    SeriesAsc,
}

impl PostOrder {
    /// The cursor that continues a listing after `last`.
    #[must_use]
    pub fn cursor(self, last: &PostSummary) -> PostCursor {
        let key = match self {
            Self::PublishedDesc => last.published_at,
            Self::UpdatedDesc => Some(last.updated_at),
            Self::SeriesAsc => last.series_position,
        };
        PostCursor { key, id: last.id }
    }
}

/// Keyset cursor: the sort value and id of the last row of the previous page; the next page
/// starts strictly after it. `key` is `None` only for a `SeriesAsc` row without a position;
/// a `None` key with the other orders is `InvalidInput`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostCursor {
    pub key: Option<i64>,
    pub id: PostId,
}

/// How many posts hold each status, each at most [`COUNT_CAP`](crate::COUNT_CAP) (shared with
/// comments: reading every post of a huge site on each admin view would spend the D1 read budget); a status with none is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostCounts {
    pub draft: i64,
    pub scheduled: i64,
    pub published: i64,
    pub trashed: i64,
}

impl PostCounts {
    /// Adds `n` posts of `status`.
    pub fn add(&mut self, status: PostStatus, n: i64) {
        match status {
            PostStatus::Draft => self.draft += n,
            PostStatus::Scheduled => self.scheduled += n,
            PostStatus::Published => self.published += n,
            PostStatus::Trashed => self.trashed += n,
        }
    }
}

/// Every filter set must hold; `None` means any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostQuery {
    pub kind: Option<PostKind>,
    pub status: Option<PostStatus>,
    pub lang: Option<String>,
    pub author: Option<UserId>,
    pub tag: Option<TagId>,
    pub series: Option<SeriesId>,
    pub pinned: Option<bool>,
    /// The admin list: one row per translation group (its version with the smallest id among
    /// those that pass the filters and are not in the trash), and the trash one row per
    /// version, each restorable on its own. Off: one row per version.
    pub groups: bool,
    /// Search text: every word must be a prefix of a word in the title or body (the search
    /// index, all statuses). Text without a word matches nothing.
    pub text: Option<String>,
    pub order: PostOrder,
    pub after: Option<PostCursor>,
    /// Capped at [`crate::MAX_PAGE`] + 1: a page plus the probe row for "is there more".
    pub limit: u32,
}

impl PostQuery {
    /// No filters, first page; set fields to narrow it.
    #[must_use]
    pub fn new(order: PostOrder, limit: u32) -> Self {
        Self {
            kind: None,
            status: None,
            lang: None,
            author: None,
            tag: None,
            series: None,
            pinned: None,
            groups: false,
            text: None,
            order,
            after: None,
            limit,
        }
    }
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait PostStore {
    /// One atomic write. Insert: `created_at = updated_at = now`, `version = 1`; the group is
    /// the given one (it must be the group of an existing post, else `InvalidInput`) or the
    /// new id.
    /// Insert with a `client_id` that `(author_id, client_id)` of a stored post (any status)
    /// already holds: `Ok` with that post's id and nothing written, whatever else differs;
    /// two such inserts at once make one post (a UNIQUE index decides; the loser reads it).
    /// Update, checked in this order: `PostNotFound` if absent; a trashed post is
    /// `InvalidInput` (restore first), whatever the version; `expected_version` other than
    /// the stored one is `Ok` with nothing written when the stored row already
    /// [`SavePost::matches`] this save, else `Conflict`, with the stored version in the
    /// detail. Then keeps
    /// `created_at` and the group; `updated_at = now`; `version + 1`.
    /// `InvalidInput` (checked before the row is read): status `Trashed`,
    /// scheduled/published without `published_at`, `expected_version` missing on update or
    /// set on insert. `InvalidInput` (after): a missing author, cover, series, tag, body
    /// media or revision author. `Conflict`: `(lang, slug)` or `(group, lang)` taken by
    /// another post. A failed save writes nothing.
    /// Also: replaces tags, body media and the search row; adds the revision if asked; if
    /// the old row was published and its `/<lang>/<slug>` changed, `put_redirect(old, new)`;
    /// if the new status is published, deletes the redirect from the new path (a draft or
    /// scheduled save keeps it, so the old URL works until the post is live); bumps the
    /// content version if the old or new status is published.
    async fn save_post_outcome(&self, post: SavePost) -> Result<Saved>;
    /// [`PostStore::save_post_outcome`] for callers that need only the id.
    async fn save_post(&self, post: SavePost) -> Result<PostId> {
        self.save_post_outcome(post).await.map(|s| s.id)
    }
    /// `PostNotFound`.
    async fn get_post(&self, id: PostId) -> Result<Post>;
    /// [`PostStore::get_post`] plus the names of its tags, in `tag_ids` order, in the same
    /// read: the editor draws its tag chips from the post it opens, never a name at a time.
    async fn get_post_with_tag_names(&self, id: PostId) -> Result<(Post, Vec<String>)>;
    /// Records whether an undecided excerpt (`excerpt_auto` unknown) is automatic, only while the
    /// post is still at `version` and undecided: an edit or a decision made meanwhile wins. The
    /// version and `updated_at` stay (the content does not change, so an open editor sees no
    /// conflict) and the content version is not bumped (readers see nothing new). `Ok(false)`:
    /// nothing written (moved on, decided, or no such post).
    async fn decide_excerpt_auto(&self, id: PostId, version: i64, auto: bool) -> Result<bool>;
    /// The post `author` created with `client_id` (see [`SavePost::client_id`]), any status.
    async fn find_client_post(&self, author: UserId, client_id: &str) -> Result<Option<PostId>>;
    /// Any status.
    async fn find_post(&self, lang: &str, slug: &str) -> Result<Option<Post>>;
    /// Every post of the group, any status, ordered by lang.
    async fn list_translations(&self, group: PostId) -> Result<Vec<PostSummary>>;
    async fn list_posts(&self, query: &PostQuery) -> Result<Vec<PostSummary>>;
    /// Every version (any status) of each of `groups`, by group then language: what a list row
    /// says about the other languages of its post. 1 query (0 for none), by `posts_group_lang`.
    async fn list_group_langs(&self, groups: &[PostId]) -> Result<Vec<GroupLang>>;
    /// Posts per status, any status (trash included), of `kind` and `lang` when given; each
    /// count stops at [`COUNT_CAP`](crate::COUNT_CAP). With `groups`, the live statuses count
    /// translation groups as [`PostQuery::groups`] lists them (the trash still counts versions).
    async fn count_posts_by_status(
        &self,
        kind: Option<PostKind>,
        lang: Option<&str>,
        groups: bool,
    ) -> Result<PostCounts>;
    /// `PostNotFound`; `InvalidInput` if already trashed. Keeps the old status in
    /// `trashed_from`; `updated_at = now`; `version + 1`; bumps if it was published.
    /// Sets only the word goal, if the stored version is `expected_version`: `version + 1`,
    /// `updated_at` kept (a goal is not an edit readers see), no bump. `PostNotFound`;
    /// `InvalidInput` if trashed (as [`Self::save_post`]); `Conflict` on another version.
    async fn set_word_goal(
        &self,
        id: PostId,
        expected_version: i64,
        goal: Option<i64>,
    ) -> Result<()>;
    async fn trash_post(&self, id: PostId, now: i64) -> Result<()>;
    /// `PostNotFound`; `InvalidInput` if not trashed. Back to `trashed_from`;
    /// `updated_at = now`; `version + 1`; if that is published, deletes the redirect from
    /// its path (it is live again) and bumps.
    async fn restore_post(&self, id: PostId, now: i64) -> Result<()>;
    /// Permanent. `PostNotFound`; `InvalidInput` unless trashed. Deletes its tags, body
    /// media rows (freeing that media for deletion), revisions, comments and search row;
    /// translations are untouched. Never bumps the content version: a trashed post and its
    /// comments are not visible to readers.
    async fn delete_post(&self, id: PostId) -> Result<()>;
    /// At most `limit` scheduled posts with `published_at <= now`, earliest due first
    /// (`published_at`, id), become published in one write (the rest stay due for the next
    /// run, so a caller can bound the work that follows); returns their ids ascending; deletes the redirect from each one's path (it is live
    /// now); bumps once if any. `updated_at` is unchanged; each one's `version + 1`.
    async fn publish_due(&self, now: i64, limit: u32) -> Result<Vec<PostId>>;
    /// Newest first (`created_at` DESC, id DESC); empty for an unknown post.
    async fn list_revisions(&self, post: PostId) -> Result<Vec<Revision>>;
    /// `NotFound`.
    async fn get_revision(&self, id: RevisionId) -> Result<Revision>;
    /// Reader search in `lang`: published posts and pages matching every word of `query`
    /// (word prefixes, accents and case ignored), one per translation group: the group's
    /// representative for `lang` (the rule of `ReaderFilter`, candidates of either kind),
    /// listed only when that row matches. Newest first (`published_at` DESC, id DESC). A query
    /// without words returns nothing; user text is never passed to FTS raw (see
    /// `search::to_fts_query`).
    async fn search(&self, lang: &str, query: &str, limit: u32) -> Result<Vec<PostSummary>>;
    /// [`PostStore::search`] for `multilang` = `by_lang` (decision 2026-12-05-by-lang-strict):
    /// only the published posts and pages written in `lang`, no fallback to another language's
    /// version of a group. Same order and limits.
    async fn search_native(&self, lang: &str, query: &str, limit: u32) -> Result<Vec<PostSummary>>;
}

#[cfg(test)]
mod tests {
    use super::{PostKind, PostStatus};
    use crate::CommentStatus;
    use plumblog_model::shape;

    /// The model crate cannot see these enums, so it keeps copies for the admin's types.
    #[test]
    fn model_code_lists_match_the_enums() {
        let statuses: Vec<_> = PostStatus::ALL.iter().map(|s| s.as_str()).collect();
        let kinds: Vec<_> = PostKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(shape::POST_STATUSES, statuses);
        assert_eq!(shape::POST_KINDS, kinds);
        assert_eq!(shape::RENDER_WARNINGS, plumblog_markdown::WARNING_CODES);
        let comments: Vec<_> = CommentStatus::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(shape::COMMENT_STATUSES, comments);
        let browsers: Vec<_> = [
            crate::CommenterStatus::New,
            crate::CommenterStatus::Trusted,
            crate::CommenterStatus::Blocked,
        ]
        .iter()
        .map(|s| s.as_str())
        .collect();
        assert_eq!(shape::COMMENTER_STATUSES, browsers);
    }
}
