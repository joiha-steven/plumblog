//! Post reads, status changes and search. `save_post` lives in `post_save.rs`.

use plumblog_model::{Error, PostId, Result, RevisionId, UserId};
use plumblog_store::{
    GroupLang, Post, PostCounts, PostKind, PostQuery, PostStatus, PostStore, PostSummary, Revision,
    SavePost, Saved, search,
};
use worker::wasm_bindgen::JsValue;

use super::redirects::live_paths_of;
use super::webhooks::{PostDelivery, queue_stmt};

mod listing;
use listing::listing_sql;
mod rows;
pub(in crate::d1) use listing::Bind;
#[cfg(test)]
pub(in crate::d1) use listing::listing_shape;
pub(in crate::d1) use rows::{
    POST_COLS, SUMMARY_COLS, parse_tag_names, post_not_found, post_with_tag_names_sql, read_post,
    read_summary,
};
use rows::{REVISION_COLS, read_revision};

use super::{
    D1Store, Failure, SlugProbe, bound, changed_concurrently, int, invalid, limit, not_found,
    opt_int, storage, text,
};

/// `AND version = ?` and its parameter when the caller names the version it read.
fn at_version(version: Option<i64>) -> (&'static str, Vec<JsValue>) {
    match version {
        Some(v) => (" AND version = ?", vec![bound(v)]),
        None => ("", Vec::new()),
    }
}

/// [`explain_miss`], or `Conflict` when the caller named a version the post has left.
async fn explain_miss_at(
    store: &D1Store,
    id: PostId,
    version: Option<i64>,
    wrong_state: &str,
) -> Error {
    if let Some(expected) = version {
        let current = async {
            let s = store.stmt(
                "post_version",
                "SELECT version FROM posts WHERE id = ?",
                &[bound(id.0)],
            )?;
            match store.row(s).await? {
                Some(mut r) => Ok::<Option<i64>, Error>(Some(r.int()?)),
                None => Ok(None),
            }
        };
        match current.await {
            Ok(Some(v)) if v != expected => {
                return super::post_save::stale_version(id, v, expected);
            }
            Ok(_) => {}
            Err(e) => return e,
        }
    }
    explain_miss(store, id, wrong_state).await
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

/// A scheduled post that is due: what the publish job needs to publish it and to build its
/// `post.published` payload, read before the write so the deliveries go in the same batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuePost {
    pub id: PostId,
    /// As read; the publish writes only if it is still this.
    pub version: i64,
    pub lang: String,
    pub slug: String,
    pub title: String,
    pub published_at: i64,
    pub updated_at: i64,
}

/// The posts a publish batch moves: `?1` the JSON object `{"<id>": version}` of the due posts
/// read ([`picked_json`]), `?2` now. Still scheduled, still due and still at the version
/// read: a post edited or unscheduled since the read is left for the next run, so no payload
/// describes a post that changed after it was built.
const PICKED: &str = "id IN (SELECT CAST(key AS INTEGER) FROM json_each(?1)) \
     AND status = 'scheduled' AND published_at <= ?2 \
     AND version = json_extract(?1, '$.\"' || id || '\"')";

impl D1Store {
    /// The earliest `limit_n` due scheduled posts, by (`published_at`, id). 1 query; it walks
    /// `posts_scheduled` (migration 0024), so it reads at most `limit_n` entries however many
    /// posts are scheduled.
    ///
    /// # Errors
    ///
    /// `Storage` if D1 refuses the query.
    pub async fn due_posts(&self, now: i64, limit_n: u32) -> Result<Vec<DuePost>> {
        let s = self.stmt("due_posts", DUE_POSTS_SQL, &[bound(now), limit(limit_n)])?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(DuePost {
                    id: PostId(r.int()?),
                    version: r.int()?,
                    lang: r.text()?,
                    slug: r.text()?,
                    title: r.text()?,
                    published_at: r.int()?,
                    updated_at: r.int()?,
                })
            })
            .collect()
    }

    /// Publishes `due` (read by [`Self::due_posts`]) and queues `deliveries` in one batch, so a
    /// post never goes live without its `post.published` queued, nor the other way round. Each
    /// post is published by its own update, still scheduled, due and at the version read, and
    /// its rows are queued right after it only if it changed (a post edited or unscheduled
    /// since the read is left for the next run, with none of its rows). Deletes the redirects
    /// away from each published post's path. Returns the ids
    /// published, ascending, and how many delivery rows the batch inserted (D1's own
    /// `meta.changes` of the queue statements: fewer than were built when a webhook was
    /// deleted meanwhile). 1 batch, none when `due` is empty.
    ///
    /// # Errors
    ///
    /// `Storage` if D1 refuses the batch; then nothing was published or queued.
    pub async fn publish_posts(
        &self,
        now: i64,
        due: &[DuePost],
        deliveries: &[PostDelivery],
    ) -> Result<(Vec<PostId>, u64)> {
        if due.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let picked = picked_json(due);
        let p = || [text(&picked), bound(now)];
        // Before the updates, while the posts still match.
        let mut stmts = vec![self.stmt("publish_due_redirects", &publish_sql(), &p())?];
        let mut updates = Vec::with_capacity(due.len());
        let mut queues = Vec::new();
        for d in due {
            updates.push(stmts.len());
            stmts.push(self.stmt(
                "publish_due",
                PUBLISH_ONE_SQL,
                &[bound(d.id.0), bound(d.version), bound(now)],
            )?);
            let rows: Vec<PostDelivery> = deliveries
                .iter()
                .filter(|r| r.post == Some(d.id))
                .cloned()
                .collect();
            if let Some(q) = queue_stmt(self, &rows, None)? {
                queues.push(stmts.len());
                stmts.push(q);
            }
        }
        let results = self.batch("publish_due", stmts).await?;
        let mut ids = Vec::new();
        for (d, at) in due.iter().zip(updates) {
            if Self::changes("publish_due", &results[at])? > 0 {
                ids.push(d.id);
            }
        }
        let mut inserted = 0;
        for at in queues {
            inserted += Self::changes("queue_deliveries", &results[at])?;
        }
        ids.sort_unstable();
        Ok((ids, inserted))
    }

    /// `trash_post` with `deliveries` (its `post.deleted`, when it was published) in the same
    /// batch. `version`: the version the caller read and built them from; the trash then
    /// writes only from that version (`Conflict` otherwise, nothing written), so the event
    /// describes the post it trashed.
    ///
    /// # Errors
    ///
    /// As `trash_post`, plus `Conflict` when the post moved past `version`.
    pub async fn trash_post_queued(
        &self,
        id: PostId,
        now: i64,
        version: Option<i64>,
        deliveries: &[PostDelivery],
    ) -> Result<()> {
        let (at, at_params) = at_version(version);
        // SQLite evaluates every SET expression on the old row, so trashed_from = old status.
        let mut params = vec![int(now)?, bound(id.0)];
        params.extend(at_params);
        let up = self.stmt(
            "trash_post",
            &format!(
                "UPDATE posts SET trashed_from = status, status = 'trashed', updated_at = ?, \
                 version = version + 1 WHERE id = ? AND status <> 'trashed'{at}"
            ),
            &params,
        )?;
        let mut stmts = vec![up];
        stmts.extend(queue_stmt(self, deliveries, None)?);
        let results = self.batch("trash_post", stmts).await?;
        if Self::changes("trash_post", &results[0])? == 0 {
            // Nothing was written; only the error remains to be told apart.
            return Err(explain_miss_at(self, id, version, "is already trashed").await);
        }
        Ok(())
    }

    /// `restore_post` with `deliveries` (its `post.published`, when it goes back to
    /// published) in the same batch; `version` as in [`Self::trash_post_queued`].
    ///
    /// # Errors
    ///
    /// As `restore_post`, plus `Conflict` when the post moved past `version`.
    pub async fn restore_post_queued(
        &self,
        id: PostId,
        now: i64,
        version: Option<i64>,
        deliveries: &[PostDelivery],
        probe: Option<SlugProbe<'_>>,
    ) -> Result<()> {
        self.restore_impl(id, now, version, deliveries, probe).await
    }

    /// `probe`: the post's address as the API holds it, when it goes back to a live status;
    /// the write then checks it while multilang is off (see `save_post_impl`).
    async fn restore_impl(
        &self,
        id: PostId,
        now: i64,
        version: Option<i64>,
        deliveries: &[PostDelivery],
        probe: Option<SlugProbe<'_>>,
    ) -> Result<()> {
        let (at, at_params) = at_version(version);
        let mut params = vec![int(now)?, bound(id.0)];
        params.extend(at_params.clone());
        let up = self.stmt(
            "restore_post",
            &format!(
                "UPDATE posts SET status = trashed_from, trashed_from = NULL, updated_at = ?, \
                 version = version + 1 WHERE id = ? AND status = 'trashed'{at}"
            ),
            &params,
        )?;
        // Before the update, while the condition still holds: a post that goes back to
        // published takes its path back from any redirect away from it.
        let cond = format!("id = ? AND status = 'trashed' AND trashed_from = 'published'{at}");
        let mut params = vec![bound(id.0)];
        params.extend(at_params.clone());
        params.push(bound(id.0));
        params.extend(at_params);
        let take_path = self.stmt(
            "restore_post_take_path",
            &format!(
                "DELETE FROM redirects WHERE from_path IN {}",
                live_paths_of(&cond)
            ),
            &params,
        )?;
        let mut stmts = vec![take_path, up];
        stmts.extend(queue_stmt(self, deliveries, None)?);
        // Back to a live status while off takes the address again: checked in the write.
        if let Some(probe) = probe {
            stmts.insert(0, self.slug_free_guard(probe)?);
        }
        let first = usize::from(probe.is_some());
        let results = match self.batch_guarded("restore_post", stmts).await {
            Ok(r) => r,
            Err(Failure::Guard) => {
                if let Some(probe) = probe
                    && let Some(e) = self.slug_refusal(probe).await?
                {
                    return Err(e);
                }
                return Err(changed_concurrently("restore_post"));
            }
            Err(Failure::Error(e)) => return Err(e),
        };
        if Self::changes("restore_post", &results[first + 1])? == 0 {
            return Err(explain_miss_at(self, id, version, "is not trashed").await);
        }
        Ok(())
    }
}

/// The `?1` of [`PICKED`].
pub(super) fn picked_json(due: &[DuePost]) -> String {
    let picked: serde_json::Map<String, serde_json::Value> = due
        .iter()
        .map(|d| (d.id.0.to_string(), serde_json::Value::from(d.version)))
        .collect();
    serde_json::Value::Object(picked).to_string()
}

/// [`D1Store::publish_posts`]' statements for all the posts, each bound to the picked JSON
/// and now: the redirects away from the posts' paths.
pub(super) fn publish_sql() -> String {
    format!(
        "DELETE FROM redirects WHERE from_path IN {}",
        live_paths_of(PICKED)
    )
}

/// One post's publish (id, version read, now), by primary key; its queue statement follows.
pub(super) const PUBLISH_ONE_SQL: &str = "UPDATE posts SET status = 'published', \
     version = version + 1 WHERE id = ? AND version = ? AND status = 'scheduled' \
     AND published_at <= ?";

/// [`D1Store::due_posts`]: on `posts_scheduled (status, published_at)`, in order, no sort.
pub(super) const DUE_POSTS_SQL: &str = "SELECT id, version, lang, slug, title, published_at, \
     updated_at FROM posts WHERE status = 'scheduled' AND published_at <= ? \
     ORDER BY published_at, id LIMIT ?";

impl PostStore for D1Store {
    async fn save_post_outcome(&self, post: SavePost) -> Result<Saved> {
        self.save_post_impl(post, &[], false).await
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

    // 1 query: every version of the groups, by `posts_group_lang` (one entry per language).
    async fn list_group_langs(&self, groups: &[PostId]) -> Result<Vec<GroupLang>> {
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; groups.len()].join(", ");
        let params: Vec<JsValue> = groups.iter().map(|g| bound(g.0)).collect();
        let s = self.stmt(
            "list_group_langs",
            &format!(
                "SELECT p.translation_group, p.id, p.lang, p.status FROM posts p INDEXED BY \
                 posts_group_lang WHERE p.translation_group IN ({marks}) \
                 ORDER BY p.translation_group, p.lang"
            ),
            &params,
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(GroupLang {
                    group: PostId(r.int()?),
                    id: PostId(r.int()?),
                    lang: r.text()?,
                    status: r.code("post status", PostStatus::parse)?,
                })
            })
            .collect()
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
        groups: bool,
    ) -> Result<PostCounts> {
        let mut once = Vec::new();
        if let Some(k) = kind {
            once.push(text(k.as_str()));
        }
        if let Some(l) = lang {
            once.push(text(l));
        }
        // The same filter binds once per status, and again for each group probe.
        let per = if groups { 2 } else { 1 };
        let params: Vec<JsValue> = (0..4)
            .flat_map(|st| {
                let n = if groups && st < 3 { per } else { 1 };
                (0..n)
                    .flat_map(|_| once.iter().cloned())
                    .collect::<Vec<_>>()
            })
            .collect();
        let s = self.stmt(
            "count_posts_by_status",
            &super::reader_sql::post_counts(kind.is_some(), lang.is_some(), groups),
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
        self.trash_post_queued(id, now, None, &[]).await
    }

    async fn restore_post(&self, id: PostId, now: i64) -> Result<()> {
        self.restore_impl(id, now, None, &[], None).await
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

    // 1 query and 1 batch ([`D1Store::due_posts`], [`D1Store::publish_posts`]).
    async fn publish_due(&self, now: i64, limit_n: u32) -> Result<Vec<PostId>> {
        let due = self.due_posts(now, limit_n).await?;
        Ok(self.publish_posts(now, &due, &[]).await?.0)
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

    // 1 query (by_lang search), 0 for a query without words.
    async fn search_native(
        &self,
        lang: &str,
        query: &str,
        limit_n: u32,
    ) -> Result<Vec<PostSummary>> {
        let Some(fts) = search::to_fts_query(query) else {
            return Ok(Vec::new());
        };
        let params = [text(&fts), text(lang), limit(limit_n)];
        let s = self.stmt(
            "search_native",
            &super::reader_sql::search_native(),
            &params,
        )?;
        self.rows(s).await?.iter_mut().map(read_summary).collect()
    }
}

#[cfg(test)]
mod plans {
    use super::super::reader_sql::plans::{db, plan};
    use super::{Bind, SUMMARY_COLS, listing_shape};
    use plumblog_model::{PostId, SeriesId, TagId, UserId};
    use plumblog_store::{PostCursor, PostKind, PostOrder, PostQuery, PostStatus};
    use rusqlite::{Connection, params_from_iter, types::Value};

    /// Queries the admin and the API can send with search text: every filter, both orders, a
    /// cursor, built by `listing_shape` itself (the SQL D1 runs).
    fn searches() -> Vec<(&'static str, PostQuery)> {
        let base = |order| {
            let mut q = PostQuery::new(order, 21);
            q.text = Some("dalat".into());
            q
        };
        let with = |f: &dyn Fn(&mut PostQuery)| {
            let mut q = base(PostOrder::UpdatedDesc);
            f(&mut q);
            q
        };
        vec![
            ("text only", base(PostOrder::UpdatedDesc)),
            ("kind", with(&|q| q.kind = Some(PostKind::Post))),
            (
                "kind and status",
                with(&|q| {
                    q.kind = Some(PostKind::Post);
                    q.status = Some(PostStatus::Published);
                }),
            ),
            (
                "status and author",
                with(&|q| {
                    q.status = Some(PostStatus::Draft);
                    q.author = Some(UserId(1));
                }),
            ),
            ("tag", with(&|q| q.tag = Some(TagId(1)))),
            ("series", with(&|q| q.series = Some(SeriesId(1)))),
            ("lang", with(&|q| q.lang = Some("vi".into()))),
            ("pinned", with(&|q| q.pinned = Some(true))),
            ("order published", base(PostOrder::PublishedDesc)),
            ("order published, kind, status, tag", {
                let mut q = base(PostOrder::PublishedDesc);
                q.kind = Some(PostKind::Post);
                q.status = Some(PostStatus::Published);
                q.tag = Some(TagId(1));
                q
            }),
            ("order series", base(PostOrder::SeriesAsc)),
            (
                "cursor, updated",
                with(&|q| {
                    q.kind = Some(PostKind::Post);
                    q.after = Some(PostCursor {
                        key: Some(5),
                        id: PostId(5),
                    });
                }),
            ),
            ("cursor, published", {
                let mut q = base(PostOrder::PublishedDesc);
                q.after = Some(PostCursor {
                    key: Some(5),
                    id: PostId(5),
                });
                q
            }),
        ]
    }

    fn sql_of(q: &PostQuery) -> (String, Vec<Value>) {
        let (from, tail, binds) = listing_shape(q).unwrap();
        let args = binds
            .into_iter()
            .map(|b| match b {
                Bind::Text(s) => Value::Text(s),
                Bind::Int(n) | Bind::Bound(n) => Value::Integer(n),
                Bind::Flag(f) => Value::Integer(i64::from(f)),
                Bind::Probe(n) => Value::Integer(i64::from(n)),
            })
            .collect();
        (format!("SELECT {SUMMARY_COLS} FROM {from} {tail}"), args)
    }

    /// Every search the listing can make starts from the FTS hits and reaches each post by
    /// primary key: whatever filters it carries, SQLite never walks `posts` or `posts_admin`
    /// (on a 15k-post site that is every post of a status per keystroke).
    #[test]
    fn list_search_never_scans_posts() {
        let c = db();
        for (name, q) in searches() {
            let (sql, _) = sql_of(&q);
            let lines = plan(&c, &sql);
            let all = lines.join("\n");
            println!("{name}:\n{all}");
            assert!(
                lines
                    .iter()
                    .any(|l| l == "SCAN posts_fts VIRTUAL TABLE INDEX 0:M2"),
                "{name}: MATCH reads the index:\n{all}"
            );
            assert!(
                lines
                    .iter()
                    .any(|l| l == "SEARCH p USING INTEGER PRIMARY KEY (rowid=?)"),
                "{name}: posts by primary key from the hits:\n{all}"
            );
            assert!(
                !lines.iter().any(|l| l.contains("posts_admin")),
                "{name}: never walks posts_admin:\n{all}"
            );
            assert!(
                !lines
                    .iter()
                    .any(|l| l == "SCAN p" || l.starts_with("SCAN p ")),
                "{name}: no scan of posts:\n{all}"
            );
        }
    }

    /// The admin list with `groups`: a row's earlier versions are probed through
    /// `posts_group_lang` (one entry per language), with and without search text, and the
    /// grouping adds no scan of `posts` or sort.
    #[test]
    fn grouped_list_probes_siblings_by_group_lang() {
        let c = db();
        for text in [None, Some("dalat")] {
            let mut q = PostQuery::new(PostOrder::UpdatedDesc, 21);
            q.groups = true;
            q.kind = Some(PostKind::Post);
            q.text = text.map(str::to_owned);
            let (sql, _) = sql_of(&q);
            let all = plan(&c, &sql).join("\n");
            q.groups = false;
            let plain = plan(&c, &sql_of(&q).0).join("\n");
            assert_eq!(
                all.contains("TEMP B-TREE"),
                plain.contains("TEMP B-TREE"),
                "{text:?}: grouping adds no sort:\n{all}\nagainst\n{plain}"
            );
            assert!(
                all.contains("posts_group_lang (translation_group=?"),
                "{text:?}: siblings by their group:\n{all}"
            );
            assert!(
                !all.contains("SCAN x"),
                "{text:?}: no scan of the sibling probe:\n{all}"
            );
        }
    }

    /// A page of the admin list on 6,000 posts (3,000 groups in two languages) costs a small
    /// extra for `groups`: one `posts_group_lang` probe per row the query reads. A list with
    /// no status reads the newest 21 of each status (`list_arms`; it once read and sorted every
    /// post of the kind: 270,473 steps); measured: 21 rows, plain 2,121, grouped 3,238.
    #[test]
    fn grouped_list_page_costs_a_bounded_extra() {
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 6000) \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) \
             SELECT i, 'post', (i + 1) / 2, CASE i % 2 WHEN 1 THEN 'en' ELSE 'vi' END, 'p' || i, \
               'published', i, 1, 't', 'm', 'h', i, i FROM n;",
        )
        .unwrap();
        let steps = |q: &PostQuery| {
            let (sql, args) = sql_of(q);
            let mut st = c.prepare(&sql).unwrap();
            let mut rows = st.query(params_from_iter(args)).unwrap();
            let mut n = 0;
            while rows.next().unwrap().is_some() {
                n += 1;
            }
            drop(rows);
            (n, st.get_status(rusqlite::StatementStatus::VmStep))
        };
        let mut q = PostQuery::new(PostOrder::UpdatedDesc, 21);
        q.kind = Some(PostKind::Post);
        let (rows, plain) = steps(&q);
        q.groups = true;
        let (grouped_rows, grouped) = steps(&q);
        println!(
            "page of {rows} rows: plain {plain} steps, grouped {grouped_rows} rows {grouped} steps"
        );
        assert_eq!((rows, grouped_rows), (21, 21));
        assert!(grouped * 10 < plain * 17, "{grouped} steps against {plain}");
        // A later page costs about the first (4 status arms, each at most a page).
        q.after = Some(PostCursor {
            key: Some(2_000),
            id: PostId(2_000),
        });
        let (_, deep) = steps(&q);
        println!("deep page grouped {deep} steps");
        assert!(deep < 5_000, "{deep} steps");
    }

    /// A search on a 15,000-post site (14,700 published), in SQLite VM steps (they follow D1's
    /// rows read, like the reader's tests), through `listing_shape`. Every post has the word
    /// `common` in its body, every 100th (id 1, 101, ...) `dalat` in its title. Measured, kind
    /// `post`: 8,126 and 8,427 (with `status`) for the 150-hit word, 763,636 and 774,237 for the
    /// 14,700+ hits of the common one (about 52 per hit), 15 for none (7,376, 7,677, 688,836,
    /// 701,537 and 14 before 0042's ordered tag read). The bounds sit just above, so a
    /// plan that gets dearer fails here. Cost follows the hits, not the posts or the filters: a
    /// status filter used to walk `posts_admin` instead (132,715 for the 150-hit word).
    #[test]
    fn list_search_reads_a_bounded_number_of_rows() {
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
        let run = |c: &Connection, q: &PostQuery| -> (usize, i32) {
            let (sql, args) = sql_of(q);
            let mut st = c.prepare(&sql).unwrap();
            let n = st
                .query_map(params_from_iter(args.iter()), |_| Ok(()))
                .unwrap()
                .count();
            (n, st.get_status(rusqlite::StatementStatus::VmStep))
        };
        let q_of = |text: &str, status: Option<PostStatus>| {
            let mut q = PostQuery::new(PostOrder::UpdatedDesc, 21);
            q.text = Some(text.into());
            q.kind = Some(PostKind::Post);
            q.status = status;
            q
        };
        for (name, q, max_steps) in [
            ("rare word", q_of("dalat", None), 8_300),
            (
                "rare word, published",
                q_of("dalat", Some(PostStatus::Published)),
                8_600,
            ),
            ("common word", q_of("common", None), 775_000),
            (
                "common word, published",
                q_of("common", Some(PostStatus::Published)),
                785_000,
            ),
            (
                "no hit, published",
                q_of("zzz", Some(PostStatus::Published)),
                100,
            ),
        ] {
            let (n, steps) = run(&c, &q);
            println!("{name}: {n} rows listed, {steps} steps");
            assert!(steps < max_steps, "{name}: {steps} steps");
        }
    }
}
