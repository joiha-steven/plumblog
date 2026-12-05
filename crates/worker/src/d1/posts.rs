//! Post reads, status changes and search. `save_post` lives in `post_save.rs`.

use plumblog_model::{
    Error, ErrorCode, MediaId, PostId, Result, RevisionId, SeriesId, TagId, UserId,
};
use plumblog_store::{
    GroupLang, Post, PostCounts, PostCursor, PostKind, PostOrder, PostQuery, PostStatus, PostStore,
    PostSummary, Revision, SavePost, Saved, search,
};
use worker::wasm_bindgen::JsValue;

use super::redirects::live_paths_of;
use super::webhooks::{PostDelivery, queue_stmt};

use super::{
    D1Store, Failure, Row, SlugProbe, bound, bump_if, changed_concurrently, flag, int, invalid,
    limit, not_found, opt_int, probe_limit, slug_clash_error, storage, text,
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

/// A listing parameter before it becomes a JS value (which only exists in the Worker), so the
/// SQL a query makes can be checked natively.
enum Bind {
    Text(String),
    Int(i64),
    Flag(bool),
    Bound(i64),
    Probe(u32),
}

/// `listing_shape` for D1: the same SQL with its parameters as JS values.
fn listing_sql(q: &PostQuery) -> Result<(&'static str, String, Vec<JsValue>)> {
    let (from, tail, binds) = listing_shape(q)?;
    let params = binds
        .into_iter()
        .map(|b| match b {
            Bind::Text(s) => Ok(text(&s)),
            Bind::Int(n) => int(n),
            Bind::Flag(f) => Ok(flag(f)),
            Bind::Bound(n) => Ok(bound(n)),
            Bind::Probe(n) => Ok(probe_limit(n)),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((from, tail, params))
}

/// The filters of a listing on the rows aliased `a` (`p`: the rows listed; `x`: the group's
/// other versions, see [`PostQuery::groups`]), as SQL fragments and their parameters. Search
/// text is not here: the listed rows start from the FTS hits, a sibling probes them by id.
fn filters(q: &PostQuery, a: &str) -> (Vec<String>, Vec<Bind>) {
    let mut wh: Vec<String> = Vec::new();
    let mut params: Vec<Bind> = Vec::new();
    if let Some(k) = q.kind {
        wh.push(format!("{a}.kind = ?"));
        params.push(Bind::Text(k.as_str().into()));
    }
    if let Some(s) = q.status {
        wh.push(format!("{a}.status = ?"));
        params.push(Bind::Text(s.as_str().into()));
    }
    if let Some(l) = &q.lang {
        wh.push(format!("{a}.lang = ?"));
        params.push(Bind::Text(l.clone()));
    }
    if let Some(au) = q.author {
        wh.push(format!("{a}.author_id = ?"));
        params.push(Bind::Int(au.0));
    }
    if let Some(t) = q.tag {
        wh.push(format!(
            "EXISTS (SELECT 1 FROM post_tags pt WHERE pt.post_id = {a}.id AND pt.tag_id = ?)"
        ));
        params.push(Bind::Int(t.0));
    }
    if let Some(x) = q.series {
        wh.push(format!("{a}.series_id = ?"));
        params.push(Bind::Int(x.0));
    }
    if let Some(b) = q.pinned {
        wh.push(format!("{a}.pinned = ?"));
        params.push(Bind::Flag(b));
    }
    (wh, params)
}

/// `WHERE`, `ORDER BY` and parameters of a listing. Only fixed fragments go into the SQL;
/// every value is a parameter.
fn listing_shape(q: &PostQuery) -> Result<(&'static str, String, Vec<Bind>)> {
    let (own, mut params) = filters(q, "p");
    let mut wh: Vec<String> = own;
    let fts = match &q.text {
        // User text never reaches MATCH raw: to_fts_query keeps only quoted word prefixes.
        // list_posts answers text without a word itself, so None here is a caller's bug.
        Some(t) => Some(
            search::to_fts_query(t)
                .ok_or_else(|| invalid("search text without a word reached the listing SQL"))?,
        ),
        None => None,
    };
    if let Some(f) = &fts {
        wh.push(LIST_TEXT.to_owned());
        params.push(Bind::Text(f.clone()));
    }
    if q.groups {
        // A trashed row stands for itself; a live one only when no live version with a smaller
        // id passes the same filters (`posts_group_lang`: one entry per language).
        let (mut x_wh, x_params) = filters(q, "x");
        x_wh.push("x.translation_group = p.translation_group".to_owned());
        x_wh.push("x.id < p.id".to_owned());
        if q.status.is_none() {
            x_wh.push("x.status <> 'trashed'".to_owned());
        }
        let mut probe_params = x_params;
        if let Some(f) = &fts {
            x_wh.push("x.id IN (SELECT rowid FROM posts_fts WHERE posts_fts MATCH ?)".to_owned());
            probe_params.push(Bind::Text(f.clone()));
        }
        wh.push(format!(
            "(p.status = 'trashed' OR NOT EXISTS (SELECT 1 FROM posts x INDEXED BY \
             posts_group_lang WHERE {}))",
            x_wh.join(" AND ")
        ));
        params.extend(probe_params);
    }
    let order = match q.order {
        PostOrder::PublishedDesc => {
            wh.push("p.published_at IS NOT NULL".to_owned());
            "p.published_at DESC, p.id DESC"
        }
        PostOrder::UpdatedDesc => "p.updated_at DESC, p.id DESC",
        // NULL positions last, like the memory store.
        PostOrder::SeriesAsc => "p.series_position IS NULL, p.series_position, p.id",
    };
    if let Some(PostCursor { key, id }) = q.after {
        match (q.order, key) {
            (PostOrder::PublishedDesc, Some(k)) => {
                wh.push("(p.published_at, p.id) < (?, ?)".to_owned());
                params.extend([Bind::Bound(k), Bind::Bound(id.0)]);
            }
            (PostOrder::UpdatedDesc, Some(k)) => {
                wh.push("(p.updated_at, p.id) < (?, ?)".to_owned());
                params.extend([Bind::Bound(k), Bind::Bound(id.0)]);
            }
            (PostOrder::SeriesAsc, Some(k)) => {
                wh.push(
                    "(p.series_position IS NULL OR p.series_position > ? \
                     OR (p.series_position = ? AND p.id > ?))"
                        .to_owned(),
                );
                params.extend([Bind::Bound(k), Bind::Bound(k), Bind::Bound(id.0)]);
            }
            (PostOrder::SeriesAsc, None) => {
                wh.push("(p.series_position IS NULL AND p.id > ?)".to_owned());
                params.push(Bind::Bound(id.0));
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
    params.push(Bind::Probe(q.limit));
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
    /// away from each published post's path and bumps once if any. Returns the ids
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
        let [redirects, cond] = publish_sql();
        // Before the updates, while the posts still match.
        let mut stmts = vec![
            self.stmt("publish_due_redirects", &redirects, &p())?,
            bump_if(self, &cond, &p())?,
        ];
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
        // The bump reads the status inside the same transaction, before the update.
        let mut params = vec![bound(id.0)];
        params.extend(at_params.clone());
        let bump = bump_if(
            self,
            &format!("EXISTS (SELECT 1 FROM posts WHERE id = ? AND status = 'published'{at})"),
            &params,
        )?;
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
        let mut stmts = vec![bump, up];
        stmts.extend(queue_stmt(self, deliveries, None)?);
        let results = self.batch("trash_post", stmts).await?;
        if Self::changes("trash_post", &results[1])? == 0 {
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
    ) -> Result<()> {
        self.restore_impl(id, now, version, deliveries, true).await
    }

    /// `one_address` as in `save_post_impl`.
    async fn restore_impl(
        &self,
        id: PostId,
        now: i64,
        version: Option<i64>,
        deliveries: &[PostDelivery],
        one_address: bool,
    ) -> Result<()> {
        let (at, at_params) = at_version(version);
        let mut params = vec![bound(id.0)];
        params.extend(at_params.clone());
        let bump = bump_if(
            self,
            &format!(
                "EXISTS (SELECT 1 FROM posts WHERE id = ? AND status = 'trashed' \
                 AND trashed_from = 'published'{at})"
            ),
            &params,
        )?;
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
        let mut stmts = vec![bump, take_path, up];
        stmts.extend(queue_stmt(self, deliveries, None)?);
        // Back to a live status while off takes the address again: checked in the write. A
        // trashed post's slug cannot change, so reading it here is safe.
        let post = self.get_post(id).await.ok();
        let probe = post.as_ref().filter(|_| one_address).and_then(|p| {
            let back = p.trashed_from?;
            matches!(back, PostStatus::Published | PostStatus::Scheduled).then(|| SlugProbe {
                id: id.0,
                group: p.translation_group.0,
                kind: p.kind.as_str(),
                slug: &p.slug,
            })
        });
        if let Some(probe) = probe {
            stmts.insert(0, self.slug_free_guard(probe)?);
        }
        let first = usize::from(probe.is_some());
        let results = match self.batch_guarded("restore_post", stmts).await {
            Ok(r) => r,
            Err(Failure::Guard) => {
                if let Some(probe) = probe
                    && let Some(other) = self.slug_clash_if_off(probe).await?
                {
                    return Err(slug_clash_error(probe.slug, other));
                }
                return Err(changed_concurrently("restore_post"));
            }
            Err(Failure::Error(e)) => return Err(e),
        };
        if Self::changes("restore_post", &results[first + 2])? == 0 {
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
/// and now: the redirects away from the posts' paths, and the condition of the version bump.
pub(super) fn publish_sql() -> [String; 2] {
    [
        format!(
            "DELETE FROM redirects WHERE from_path IN {}",
            live_paths_of(PICKED)
        ),
        format!("EXISTS (SELECT 1 FROM posts WHERE {PICKED})"),
    ]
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
        self.restore_impl(id, now, None, &[], false).await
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
    /// only a `kind` filter reads and sorts every post of the kind today (no index for it), the
    /// admin's usual status filter does not; measured here: 21 rows, plain 270,473 steps,
    /// grouped 285,474 (+5.5%), the page after a cursor 147,459.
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
        assert!(grouped * 10 < plain * 12, "{grouped} steps against {plain}");
        // A later page costs no more than the first.
        q.after = Some(PostCursor {
            key: Some(2_000),
            id: PostId(2_000),
        });
        let (_, deep) = steps(&q);
        println!("deep page grouped {deep} steps");
        assert!(deep < plain, "{deep} steps against {plain}");
    }

    /// A search on a 15,000-post site (14,700 published), in SQLite VM steps (they follow D1's
    /// rows read, like the reader's tests), through `listing_shape`. Every post has the word
    /// `common` in its body, every 100th (id 1, 101, ...) `dalat` in its title. Measured, kind
    /// `post`: 7,376 and 7,677 (with `status`) for the 150-hit word, 688,836 and 701,537 for the
    /// 14,700+ hits of the common one (about 46 per hit), 14 for none. The bounds sit just above, so a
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
            ("rare word", q_of("dalat", None), 7_500),
            (
                "rare word, published",
                q_of("dalat", Some(PostStatus::Published)),
                7_800,
            ),
            ("common word", q_of("common", None), 700_000),
            (
                "common word, published",
                q_of("common", Some(PostStatus::Published)),
                710_000,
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
