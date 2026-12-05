//! Post reads, status changes and search. `save_post` lives in `post_save.rs`.

use plumblog_model::{
    Error, ErrorCode, MediaId, PostId, Result, RevisionId, SeriesId, TagId, UserId,
};
use plumblog_store::{
    Post, PostCounts, PostCursor, PostKind, PostOrder, PostQuery, PostStatus, PostStore,
    PostSummary, Revision, SavePost, Saved, search,
};
use worker::wasm_bindgen::JsValue;

use super::redirects::live_paths_of;

use super::{
    D1Store, Row, bound, bump_if, flag, int, invalid, limit, not_found, opt_int, probe_limit,
    storage, text,
};

/// Every `posts` column, in [`read_post`] order, with tag ids as one text column so a post
/// and its tags are one query.
pub(super) const POST_COLS: &str = "p.id, p.kind, p.translation_group, p.lang, p.slug, p.status, \
     p.trashed_from, p.published_at, p.author_id, p.title, p.markdown, p.html, p.toc_json, \
     p.excerpt, p.excerpt_auto, p.word_count, p.reading_minutes, p.pinned, p.comments_enabled, \
     p.cover_media_id, p.series_id, p.series_position, p.word_goal, p.created_at, p.updated_at, \
     p.version, (SELECT group_concat(tag_id) FROM post_tags WHERE post_id = p.id)";

/// [`POST_COLS`] without the bodies: list pages never load them.
pub(super) const SUMMARY_COLS: &str = "p.id, p.kind, p.translation_group, p.lang, p.slug, p.status, \
     p.trashed_from, p.published_at, p.author_id, p.title, \
     p.excerpt, p.excerpt_auto, p.word_count, p.reading_minutes, p.pinned, p.comments_enabled, \
     p.cover_media_id, p.series_id, p.series_position, p.created_at, p.updated_at, p.version, \
     (SELECT group_concat(tag_id) FROM post_tags WHERE post_id = p.id)";

/// `get_post_with_tag_names`: [`POST_COLS`] plus the post's tags as one JSON array of
/// `{"id", "name"}` objects (`json_group_array`, JSON1 in D1). JSON, not a separator-joined
/// list: any character a stored name holds (control characters from an old dump included)
/// round-trips, so a tag name can never make a post unreadable. Pairs, not a second list, so the
/// order the aggregate picks cannot mismatch ids and names.
pub(super) fn post_with_tag_names_sql() -> String {
    format!(
        "SELECT {POST_COLS}, \
         (SELECT json_group_array(json_object('id', t.id, 'name', t.name)) \
         FROM post_tags pt JOIN tags t ON t.id = pt.tag_id WHERE pt.post_id = p.id) \
         FROM posts p WHERE p.id = ?"
    )
}

const REVISION_COLS: &str = "id, post_id, author_id, title, markdown, created_at";

pub(super) fn post_not_found(id: PostId) -> Error {
    Error::new(ErrorCode::PostNotFound, format!("post {} not found", id.0))
}

/// `"3,1,2"` from `group_concat` -> ascending ids.
fn tag_ids(r: &mut Row) -> Result<Vec<TagId>> {
    let Some(list) = r.opt_text()? else {
        return Ok(Vec::new());
    };
    let mut ids = list
        .split(',')
        .map(|s| {
            s.parse::<i64>()
                .map(TagId)
                .map_err(|_| storage("post_tags", &format!("bad tag id list {list:?}")))
        })
        .collect::<Result<Vec<TagId>>>()?;
    ids.sort_unstable();
    Ok(ids)
}

/// The JSON array of [`post_with_tag_names_sql`] -> the names in `ids` order. An array that
/// does not parse, or an id with no entry, is a storage error: never a chip with a wrong name.
pub(super) fn parse_tag_names(list: &str, ids: &[TagId]) -> Result<Vec<String>> {
    let bad = || {
        storage(
            "tags",
            &format!("bad tag name list {list:?} for ids {ids:?}"),
        )
    };
    // No tags: the aggregate over no rows is "[]"; an absent column reads as "".
    let entries: Vec<serde_json::Value> = if list.is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(list).map_err(|_| bad())?
    };
    let mut pairs = Vec::with_capacity(entries.len());
    for e in &entries {
        let id = e
            .get("id")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(bad)?;
        let name = e
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(bad)?;
        pairs.push((TagId(id), name));
    }
    if pairs.len() != ids.len() {
        return Err(bad());
    }
    ids.iter()
        .map(|id| {
            pairs
                .iter()
                .find(|(t, _)| t == id)
                .map(|(_, n)| (*n).to_owned())
                .ok_or_else(bad)
        })
        .collect()
}

pub(super) fn read_post(r: &mut Row) -> Result<Post> {
    Ok(Post {
        id: PostId(r.int()?),
        kind: r.code("post kind", PostKind::parse)?,
        translation_group: PostId(r.int()?),
        lang: r.text()?,
        slug: r.text()?,
        status: r.code("post status", PostStatus::parse)?,
        trashed_from: r.opt_code("post status", PostStatus::parse)?,
        published_at: r.opt_int()?,
        author_id: UserId(r.int()?),
        title: r.text()?,
        markdown: r.text()?,
        html: r.text()?,
        toc_json: r.text()?,
        excerpt: r.text()?,
        excerpt_auto: r.opt_flag()?,
        word_count: r.int()?,
        reading_minutes: r.int()?,
        pinned: r.flag()?,
        comments_enabled: r.flag()?,
        cover_media_id: r.opt_int()?.map(MediaId),
        series_id: r.opt_int()?.map(SeriesId),
        series_position: r.opt_int()?,
        word_goal: r.opt_int()?,
        created_at: r.int()?,
        updated_at: r.int()?,
        version: r.int()?,
        tag_ids: tag_ids(r)?,
    })
}

pub(super) fn read_summary(r: &mut Row) -> Result<PostSummary> {
    Ok(PostSummary {
        id: PostId(r.int()?),
        kind: r.code("post kind", PostKind::parse)?,
        translation_group: PostId(r.int()?),
        lang: r.text()?,
        slug: r.text()?,
        status: r.code("post status", PostStatus::parse)?,
        trashed_from: r.opt_code("post status", PostStatus::parse)?,
        published_at: r.opt_int()?,
        author_id: UserId(r.int()?),
        title: r.text()?,
        excerpt: r.text()?,
        excerpt_auto: r.opt_flag()?,
        word_count: r.int()?,
        reading_minutes: r.int()?,
        pinned: r.flag()?,
        comments_enabled: r.flag()?,
        cover_media_id: r.opt_int()?.map(MediaId),
        series_id: r.opt_int()?.map(SeriesId),
        series_position: r.opt_int()?,
        created_at: r.int()?,
        updated_at: r.int()?,
        version: r.int()?,
        tag_ids: tag_ids(r)?,
    })
}

fn read_revision(r: &mut Row) -> Result<Revision> {
    Ok(Revision {
        id: RevisionId(r.int()?),
        post_id: PostId(r.int()?),
        author_id: r.opt_int()?.map(UserId),
        title: r.text()?,
        markdown: r.text()?,
        created_at: r.int()?,
    })
}

/// The listing's search filter: a set of FTS hits, so posts are reached by primary key or an
/// index (the plan test below pins it: a search never scans `posts`).
const LIST_TEXT: &str = "posts_fts MATCH ?";
/// `FROM` of a listing: with search text it starts from the FTS hits (CROSS JOIN fixes the loop
/// order), so a status or kind filter cannot make SQLite walk `posts_admin` over every post of
/// that status, which D1 (no ANALYZE) would choose: 132,715 steps per keystroke on 15,000 posts.
const LIST_FROM_TEXT: &str = "posts_fts CROSS JOIN posts p ON p.id = posts_fts.rowid";

/// `WHERE`, `ORDER BY` and parameters of a listing. Only fixed fragments go into the SQL;
/// every value is a parameter.
fn listing_sql(q: &PostQuery) -> Result<(&'static str, String, Vec<JsValue>)> {
    let mut wh: Vec<&str> = Vec::new();
    let mut params: Vec<JsValue> = Vec::new();
    if let Some(k) = q.kind {
        wh.push("p.kind = ?");
        params.push(text(k.as_str()));
    }
    if let Some(s) = q.status {
        wh.push("p.status = ?");
        params.push(text(s.as_str()));
    }
    if let Some(l) = &q.lang {
        wh.push("p.lang = ?");
        params.push(text(l));
    }
    if let Some(a) = q.author {
        wh.push("p.author_id = ?");
        params.push(int(a.0)?);
    }
    if let Some(t) = q.tag {
        wh.push("EXISTS (SELECT 1 FROM post_tags pt WHERE pt.post_id = p.id AND pt.tag_id = ?)");
        params.push(int(t.0)?);
    }
    if let Some(x) = q.series {
        wh.push("p.series_id = ?");
        params.push(int(x.0)?);
    }
    if let Some(b) = q.pinned {
        wh.push("p.pinned = ?");
        params.push(flag(b));
    }
    if let Some(t) = &q.text {
        // User text never reaches MATCH raw: to_fts_query keeps only quoted word prefixes.
        // list_posts answers text without a word itself, so None here is a caller's bug.
        let fts = search::to_fts_query(t)
            .ok_or_else(|| invalid("search text without a word reached the listing SQL"))?;
        wh.push(LIST_TEXT);
        params.push(text(&fts));
    }
    let order = match q.order {
        PostOrder::PublishedDesc => {
            wh.push("p.published_at IS NOT NULL");
            "p.published_at DESC, p.id DESC"
        }
        PostOrder::UpdatedDesc => "p.updated_at DESC, p.id DESC",
        // NULL positions last, like the memory store.
        PostOrder::SeriesAsc => "p.series_position IS NULL, p.series_position, p.id",
    };
    if let Some(PostCursor { key, id }) = q.after {
        match (q.order, key) {
            (PostOrder::PublishedDesc, Some(k)) => {
                wh.push("(p.published_at, p.id) < (?, ?)");
                params.extend([bound(k), bound(id.0)]);
            }
            (PostOrder::UpdatedDesc, Some(k)) => {
                wh.push("(p.updated_at, p.id) < (?, ?)");
                params.extend([bound(k), bound(id.0)]);
            }
            (PostOrder::SeriesAsc, Some(k)) => {
                wh.push(
                    "(p.series_position IS NULL OR p.series_position > ? \
                     OR (p.series_position = ? AND p.id > ?))",
                );
                params.extend([bound(k), bound(k), bound(id.0)]);
            }
            (PostOrder::SeriesAsc, None) => {
                wh.push("(p.series_position IS NULL AND p.id > ?)");
                params.push(bound(id.0));
            }
            (order, None) => {
                return Err(invalid(format!(
                    "cursor after post {} has no sort value for {order:?}",
                    id.0
                )));
            }
        }
    }
    let where_sql = if wh.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", wh.join(" AND "))
    };
    params.push(probe_limit(q.limit));
    let from = if q.text.is_some() {
        LIST_FROM_TEXT
    } else {
        "posts p"
    };
    Ok((
        from,
        format!("{where_sql} ORDER BY {order} LIMIT ?"),
        params,
    ))
}

/// Why a status change matched no row: the post is missing, or in the wrong state.
/// Nothing was written when this runs, so a read afterwards is safe.
async fn explain_miss(store: &D1Store, id: PostId, wrong_state: &str) -> Error {
    let exists = async {
        let s = store.stmt(
            "post_exists",
            "SELECT 1 FROM posts WHERE id = ?",
            &[bound(id.0)],
        )?;
        Ok::<bool, Error>(store.row(s).await?.is_some())
    };
    match exists.await {
        Ok(true) => invalid(format!("post {} {wrong_state}", id.0)),
        Ok(false) => post_not_found(id),
        Err(e) => e,
    }
}

impl PostStore for D1Store {
    async fn save_post_outcome(&self, post: SavePost) -> Result<Saved> {
        self.save_post_impl(post).await
    }

    // 1 query (post page by id): the post and its tag ids.
    async fn get_post(&self, id: PostId) -> Result<Post> {
        let s = self.stmt(
            "get_post",
            &format!("SELECT {POST_COLS} FROM posts p WHERE p.id = ?"),
            &[bound(id.0)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_post(&mut r),
            None => Err(post_not_found(id)),
        }
    }

    // 1 query (the editor opening a post, every post save answer): get_post plus a subquery
    // reading the post's post_tags keys and each tag row by primary key.
    async fn get_post_with_tag_names(&self, id: PostId) -> Result<(Post, Vec<String>)> {
        let s = self.stmt(
            "get_post_with_tag_names",
            &post_with_tag_names_sql(),
            &[bound(id.0)],
        )?;
        let Some(mut r) = self.row(s).await? else {
            return Err(post_not_found(id));
        };
        let post = read_post(&mut r)?;
        let names = parse_tag_names(&r.opt_text()?.unwrap_or_default(), &post.tag_ids)?;
        Ok((post, names))
    }

    // 1 query (the admin reading a post from before migration 0017, once): a compare-and-set,
    // as `blog` backfills (crates/cli/src/excerpt_auto.rs).
    async fn decide_excerpt_auto(&self, id: PostId, version: i64, auto: bool) -> Result<bool> {
        let s = self.stmt(
            "decide_excerpt_auto",
            "UPDATE posts SET excerpt_auto = ? WHERE id = ? AND version = ? AND excerpt_auto IS NULL",
            &[bound(i64::from(auto)), bound(id.0), bound(version)],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("decide_excerpt_auto", &r)? > 0)
    }

    // 1 query (a create carrying a client id; save_post after a lost race), on the
    // posts_author_client index.
    async fn find_client_post(&self, author: UserId, client_id: &str) -> Result<Option<PostId>> {
        let s = self.stmt(
            "find_client_post",
            "SELECT id FROM posts WHERE author_id = ? AND client_id = ?",
            &[bound(author.0), text(client_id)],
        )?;
        self.row(s)
            .await?
            .map(|mut r| r.int().map(PostId))
            .transpose()
    }

    // 1 query (reader post page /<lang>/<slug>): the post and its tag ids.
    async fn find_post(&self, lang: &str, slug: &str) -> Result<Option<Post>> {
        let s = self.stmt(
            "find_post",
            &format!("SELECT {POST_COLS} FROM posts p WHERE p.lang = ? AND p.slug = ?"),
            &[text(lang), text(slug)],
        )?;
        self.row(s)
            .await?
            .map(|mut r| read_post(&mut r))
            .transpose()
    }

    // 1 query (translation switcher, hreflang).
    async fn list_translations(&self, group: PostId) -> Result<Vec<PostSummary>> {
        let s = self.stmt(
            "list_translations",
            &format!(
                "SELECT {SUMMARY_COLS} FROM posts p WHERE p.translation_group = ? \
                 ORDER BY p.lang, p.id"
            ),
            &[bound(group.0)],
        )?;
        self.rows(s).await?.iter_mut().map(read_summary).collect()
    }

    // 1 query (home, archives, tag/author/series pages, feeds, admin list).
    // 0 queries for search text without a word (it matches nothing, like the reader's search).
    async fn list_posts(&self, query: &PostQuery) -> Result<Vec<PostSummary>> {
        if query
            .text
            .as_deref()
            .is_some_and(|t| search::to_fts_query(t).is_none())
        {
            return Ok(Vec::new());
        }
        let (from, tail, params) = listing_sql(query)?;
        let s = self.stmt(
            "list_posts",
            &format!("SELECT {SUMMARY_COLS} FROM {from} {tail}"),
            &params,
        )?;
        self.rows(s).await?.iter_mut().map(read_summary).collect()
    }

    // 1 query: four capped ranges of `posts_listing` (see `reader_sql::post_counts`).
    async fn count_posts_by_status(
        &self,
        kind: Option<PostKind>,
        lang: Option<&str>,
    ) -> Result<PostCounts> {
        let mut once = Vec::new();
        if let Some(k) = kind {
            once.push(text(k.as_str()));
        }
        if let Some(l) = lang {
            once.push(text(l));
        }
        // The same filter binds once per status.
        let params: Vec<JsValue> = (0..4).flat_map(|_| once.iter().cloned()).collect();
        let s = self.stmt(
            "count_posts_by_status",
            &super::reader_sql::post_counts(kind.is_some(), lang.is_some()),
            &params,
        )?;
        let mut r = self
            .row(s)
            .await?
            .ok_or_else(|| storage("count_posts_by_status", "no row"))?;
        Ok(PostCounts {
            draft: r.int()?,
            scheduled: r.int()?,
            published: r.int()?,
            trashed: r.int()?,
        })
    }

    async fn set_word_goal(
        &self,
        id: PostId,
        expected_version: i64,
        goal: Option<i64>,
    ) -> Result<()> {
        // One row by primary key, no column a trigger watches: the listing, search index and
        // updated_at stay as they are.
        let up = self.stmt(
            "set_word_goal",
            "UPDATE posts SET word_goal = ?, version = version + 1 \
             WHERE id = ? AND version = ? AND status <> 'trashed'",
            &[opt_int(goal)?, bound(id.0), bound(expected_version)],
        )?;
        let results = self.batch("set_word_goal", vec![up]).await?;
        if Self::changes("set_word_goal", &results[0])? == 0 {
            let current = self.get_post(id).await?;
            // As save_post: a trashed post takes no edit.
            if current.status == PostStatus::Trashed {
                return Err(invalid(format!(
                    "post {} is trashed; restore it first",
                    id.0
                )));
            }
            return Err(super::post_save::stale_version(
                id,
                current.version,
                expected_version,
            ));
        }
        Ok(())
    }

    async fn trash_post(&self, id: PostId, now: i64) -> Result<()> {
        // The bump reads the status inside the same transaction, before the update.
        let bump = bump_if(
            self,
            "EXISTS (SELECT 1 FROM posts WHERE id = ? AND status = 'published')",
            &[bound(id.0)],
        )?;
        // SQLite evaluates every SET expression on the old row, so trashed_from = old status.
        let up = self.stmt(
            "trash_post",
            "UPDATE posts SET trashed_from = status, status = 'trashed', updated_at = ?, \
             version = version + 1 WHERE id = ? AND status <> 'trashed'",
            &[int(now)?, bound(id.0)],
        )?;
        let results = self.batch("trash_post", vec![bump, up]).await?;
        if Self::changes("trash_post", &results[1])? == 0 {
            // Nothing was written; only the error remains to be told apart.
            return Err(explain_miss(self, id, "is already trashed").await);
        }
        Ok(())
    }

    async fn restore_post(&self, id: PostId, now: i64) -> Result<()> {
        let bump = bump_if(
            self,
            "EXISTS (SELECT 1 FROM posts WHERE id = ? AND status = 'trashed' \
             AND trashed_from = 'published')",
            &[bound(id.0)],
        )?;
        let up = self.stmt(
            "restore_post",
            "UPDATE posts SET status = trashed_from, trashed_from = NULL, updated_at = ?, \
             version = version + 1 WHERE id = ? AND status = 'trashed'",
            &[int(now)?, bound(id.0)],
        )?;
        // Before the update, while the condition still holds: a post that goes back to
        // published takes its path back from any redirect away from it.
        let take_path = self.stmt(
            "restore_post_take_path",
            &format!(
                "DELETE FROM redirects WHERE from_path IN {}",
                live_paths_of("id = ? AND status = 'trashed' AND trashed_from = 'published'")
            ),
            &[bound(id.0), bound(id.0)],
        )?;
        let results = self
            .batch("restore_post", vec![bump, take_path, up])
            .await?;
        if Self::changes("restore_post", &results[2])? == 0 {
            return Err(explain_miss(self, id, "is not trashed").await);
        }
        Ok(())
    }

    async fn delete_post(&self, id: PostId) -> Result<()> {
        // The search row goes only if the post goes: both carry the same condition, which
        // the first statement does not change. FK cascades remove tags, body media,
        // revisions and comments.
        let fts = self.stmt(
            "delete_post_fts",
            "DELETE FROM posts_fts WHERE rowid = ? \
             AND EXISTS (SELECT 1 FROM posts WHERE id = ? AND status = 'trashed')",
            &[bound(id.0), bound(id.0)],
        )?;
        let del = self.stmt(
            "delete_post",
            "DELETE FROM posts WHERE id = ? AND status = 'trashed'",
            &[bound(id.0)],
        )?;
        // Rows that pointed at the post's path (either spelling) have no page to reach now;
        // while it only sat in the trash they stayed, for a restore.
        let rows = self.stmt(
            "delete_post_redirects",
            &format!(
                "DELETE FROM redirects WHERE to_path IN {}",
                live_paths_of("id = ? AND status = 'trashed'")
            ),
            &[bound(id.0), bound(id.0)],
        )?;
        let results = self.batch("delete_post", vec![fts, rows, del]).await?;
        if Self::changes("delete_post", &results[2])? == 0 {
            return Err(explain_miss(self, id, "must be trashed before it is deleted").await);
        }
        Ok(())
    }

    async fn publish_due(&self, now: i64, limit_n: u32) -> Result<Vec<PostId>> {
        // One batch; every statement selects the same due set (earliest `limit_n`), which
        // only the last one changes. Paths built in SQL match `/<lang>/<slug>` from save_post.
        let due = "id IN (SELECT id FROM posts WHERE status = 'scheduled' AND published_at <= ? \
                   ORDER BY published_at, id LIMIT ?)";
        let p = || [bound(now), bound(i64::from(limit_n))];
        let redirects = self.stmt(
            "publish_due_redirects",
            &format!(
                "DELETE FROM redirects WHERE from_path IN {}",
                live_paths_of(due)
            ),
            &[p(), p()].concat(),
        )?;
        let bump = bump_if(
            self,
            &format!("EXISTS (SELECT 1 FROM posts WHERE {due})"),
            &p(),
        )?;
        let up = self.stmt(
            "publish_due",
            &format!(
                "UPDATE posts SET status = 'published', version = version + 1 WHERE {due} \
                 RETURNING id"
            ),
            &p(),
        )?;
        let results = self.batch("publish_due", vec![redirects, bump, up]).await?;
        let mut ids = Self::batch_ints("publish_due", &results[2])?
            .into_iter()
            .map(|row| {
                row.get("id")
                    .copied()
                    .map(PostId)
                    .ok_or_else(|| storage("publish_due", "RETURNING row without id"))
            })
            .collect::<Result<Vec<PostId>>>()?;
        ids.sort_unstable();
        Ok(ids)
    }

    // 1 query.
    async fn list_revisions(&self, post: PostId) -> Result<Vec<Revision>> {
        let s = self.stmt(
            "list_revisions",
            &format!(
                "SELECT {REVISION_COLS} FROM revisions WHERE post_id = ? \
                 ORDER BY created_at DESC, id DESC"
            ),
            &[bound(post.0)],
        )?;
        self.rows(s).await?.iter_mut().map(read_revision).collect()
    }

    // 1 query.
    async fn get_revision(&self, id: RevisionId) -> Result<Revision> {
        let s = self.stmt(
            "get_revision",
            &format!("SELECT {REVISION_COLS} FROM revisions WHERE id = ?"),
            &[bound(id.0)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_revision(&mut r),
            None => Err(not_found("revision", id.0)),
        }
    }

    // 1 query (reader search), 0 for a query without words.
    async fn search(&self, lang: &str, query: &str, limit_n: u32) -> Result<Vec<PostSummary>> {
        // User text never reaches MATCH raw: to_fts_query keeps only quoted word prefixes.
        let Some(fts) = search::to_fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut params = vec![text(&fts)];
        params.extend(std::iter::repeat_n(
            text(lang),
            super::reader_sql::SEARCH_LANG_BINDS,
        ));
        params.push(limit(limit_n));
        let s = self.stmt("search", &super::reader_sql::search(), &params)?;
        self.rows(s).await?.iter_mut().map(read_summary).collect()
    }
}

#[cfg(test)]
mod plans {
    use super::super::reader_sql::plans::{db, plan};
    use super::{LIST_FROM_TEXT, LIST_TEXT, SUMMARY_COLS};

    /// The admin list with `q`, as `listing_sql` builds it with and without the other filters
    /// and a cursor: SQLite reads the FTS hits and reaches posts only through an index, never a
    /// scan of `posts` (on a 15k-post site a scan reads every row per keystroke).
    #[test]
    fn list_search_never_scans_posts() {
        let c = db();
        for wh in [
            "",
            "p.kind = ? AND ",
            "p.kind = ? AND p.status = ? AND ",
            "p.status = ? AND p.author_id = ? AND ",
            "p.kind = ? AND (p.updated_at, p.id) < (?, ?) AND ",
        ] {
            let sql = format!(
                "SELECT {SUMMARY_COLS} FROM {LIST_FROM_TEXT} WHERE {wh}{LIST_TEXT} \
                 ORDER BY p.updated_at DESC, p.id DESC LIMIT ?"
            );
            let lines = plan(&c, &sql);
            let all = lines.join("\n");
            println!("{wh}:\n{all}");
            assert!(
                lines
                    .iter()
                    .any(|l| l == "SCAN posts_fts VIRTUAL TABLE INDEX 0:M2"),
                "{wh}: MATCH reads the index:\n{all}"
            );
            // Always from the hits, then each post by primary key: whatever else filters.
            assert!(
                lines
                    .iter()
                    .any(|l| l == "SEARCH p USING INTEGER PRIMARY KEY (rowid=?)"),
                "{wh}: posts by primary key from the hits:\n{all}"
            );
            assert!(
                !lines.iter().any(|l| l.contains("posts_admin")),
                "{wh}: never walks posts_admin:\n{all}"
            );
            assert!(
                !lines
                    .iter()
                    .any(|l| l == "SCAN p" || l.starts_with("SCAN p ")),
                "{wh}: no scan of posts:\n{all}"
            );
        }
    }

    /// What one admin search reads on a 15,000-post site (14,700 published), in SQLite VM steps
    /// (they follow D1's rows read, like the reader's tests). Every post has the word `common`
    /// in its body, every 100th (id 1, 101, ...) `dalat` in its title. Printed with `--nocapture`; the bounds sit
    /// just above the measured values (7,075 to 7,677 for 150 hits; 660,475 and 671,616 for 14,700
    /// to 15,000 hits, about 45 per hit; 14 for none). Cost follows the hits, not the posts or the
    /// filters: a status filter used to walk `posts_admin` instead (132,715 for a 150-hit word).
    #[test]
    fn list_search_reads_a_bounded_number_of_rows() {
        use rusqlite::{params_from_iter, types::Value};
        let c = db();
        c.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 2001 UNION ALL SELECT i + 1 FROM n WHERE i < 15000) \
             INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, \
             author_id, title, markdown, html, created_at, updated_at) \
             SELECT 'post', i, 'en', 's' || i, CASE WHEN i % 50 = 0 THEN 'draft' ELSE 'published' END, \
             i * 1000, 1, 't', 'm', 'h', i, i FROM n; \
             INSERT INTO posts_fts (rowid, title, body) \
             SELECT id, CASE WHEN id % 100 = 1 THEN 'dalat ' || id ELSE 'note ' || id END, \
               'common words of post ' || id FROM posts;",
        )
        .unwrap();
        let run = |wh: &str, extra: &[&str], fts: &str| -> (usize, i32) {
            let sql = format!(
                "SELECT {SUMMARY_COLS} FROM {LIST_FROM_TEXT} WHERE {wh}{LIST_TEXT} \
                 ORDER BY p.updated_at DESC, p.id DESC LIMIT ?"
            );
            let mut args: Vec<Value> = extra.iter().map(|e| Value::Text((*e).into())).collect();
            args.extend([Value::Text(fts.into()), Value::Integer(21)]);
            let mut st = c.prepare(&sql).unwrap();
            let n = st
                .query_map(params_from_iter(args.iter()), |_| Ok(()))
                .unwrap()
                .count();
            (n, st.get_status(rusqlite::StatementStatus::VmStep))
        };
        for (name, wh, extra, fts, max_steps) in [
            ("rare word, 150 hits", "", &[][..], "\"dalat\"*", 7_500),
            (
                "rare word, published only",
                "p.status = ? AND ",
                &["published"][..],
                "\"dalat\"*",
                7_800,
            ),
            (
                "rare word, post kind and published",
                "p.kind = ? AND p.status = ? AND ",
                &["post", "published"][..],
                "\"dalat\"*",
                8_000,
            ),
            ("word in every post", "", &[][..], "\"common\"*", 680_000),
            (
                "word in every post, published only",
                "p.status = ? AND ",
                &["published"][..],
                "\"common\"*",
                690_000,
            ),
            (
                "no hit, published only",
                "p.status = ? AND ",
                &["published"][..],
                "\"zzz\"*",
                100,
            ),
        ] {
            let (n, steps) = run(wh, extra, fts);
            println!("{name}: {n} rows listed, {steps} steps");
            assert!(steps < max_steps, "{name}: {steps} steps");
        }
    }
}
