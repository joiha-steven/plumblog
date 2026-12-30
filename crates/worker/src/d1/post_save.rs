//! `save_post`: one batch per save, with every row the save touches.

use plumblog_model::{Error, ErrorCode, PostId, Result};
use plumblog_store::{PostStatus, PostStore, SavePost, Saved, ordered_tag_ids, search};
use worker::wasm_bindgen::JsValue;

use super::posts::post_not_found;
use super::redirects::{live_paths_sql, put_redirect_stmts, site_lang};
use super::tag_order::{ids_json, save_tags_sql};
use super::webhooks::{PostDelivery, queue_stmt};
use super::{
    ANY_KIND, D1Store, Failure, GUARD_RETRIES, SlugProbe, Stmt, bound, changed_concurrently, flag,
    guard, int, invalid, opt_int, storage, text,
};

/// The `Conflict` of a save from a version that is no longer stored.
pub(super) fn stale_version(id: PostId, current: i64, expected: i64) -> Error {
    Error::new(
        ErrorCode::Conflict,
        format!(
            "post {} is at version {current}, not {expected}; reload it and edit again",
            id.0
        ),
    )
}

/// Reader URL of a post, encoded as redirects are keyed.
fn post_path(lang: &str, slug: &str) -> String {
    format!("/{lang}/{}", plumblog_model::slug::encode_path(slug))
}

/// A new post's id for statements after its INSERT in the same batch, found by the unique
/// `(lang, slug)` the caller gave; bind [`new_post_key`] after it. (`sqlite_sequence` is not
/// read: D1 does not promise it.)
pub(super) const NEW_POST_ID: &str = "(SELECT id FROM posts WHERE lang = ? AND slug = ?)";

/// The parameters of [`NEW_POST_ID`].
fn new_post_key(p: &SavePost) -> [JsValue; 2] {
    [text(&p.lang), text(&p.slug)]
}

/// `translation_group` of a new post that starts its own group, until the same batch sets it
/// to the new id. Ids start at 1, so no real group is 0.
const NO_GROUP_YET: i64 = 0;

/// What `save_post` must know about the row it replaces.
pub(super) struct Old {
    pub(super) version: i64,
    pub(super) status: PostStatus,
    pub(super) lang: String,
    pub(super) slug: String,
    pub(super) kind: String,
    pub(super) group: i64,
}

/// What a live save is checked as while multilang is off ([`D1Store::slug_free_guard`]);
/// `None` for a save that is not live (a draft holds no address).
fn live_probe(p: &SavePost, id: i64, group: i64) -> Option<SlugProbe<'_>> {
    matches!(p.status, PostStatus::Published | PostStatus::Scheduled).then(|| SlugProbe {
        id,
        group,
        kind: p.kind.as_str(),
        slug: &p.slug,
    })
}

/// [`live_probe`] of an update, only when it can take an address: it goes live, or a live post
/// changes slug, language or kind (a body edit holds the address it already had).
fn slug_probe_if_moved<'a>(p: &'a SavePost, id: PostId, old: &Old) -> Option<SlugProbe<'a>> {
    let was_live = matches!(old.status, PostStatus::Published | PostStatus::Scheduled);
    let moved =
        !was_live || p.slug != old.slug || p.lang != old.lang || p.kind.as_str() != old.kind;
    live_probe(p, id.0, old.group).filter(|_| moved)
}

/// Columns a save writes, in INSERT order after `id` and `translation_group`.
fn post_values(p: &SavePost) -> Result<Vec<JsValue>> {
    Ok(vec![
        text(p.kind.as_str()),
        text(&p.lang),
        text(&p.slug),
        text(p.status.as_str()),
        opt_int(p.published_at)?,
        int(p.author_id.0)?,
        text(&p.title),
        text(&p.markdown),
        text(&p.html),
        text(&p.toc_json),
        text(&p.excerpt),
        p.excerpt_auto.map_or(JsValue::NULL, flag),
        int(p.word_count)?,
        int(p.reading_minutes)?,
        flag(p.pinned),
        flag(p.comments_enabled),
        opt_int(p.cover_media_id.map(|m| m.0))?,
        opt_int(p.series_id.map(|s| s.0))?,
        opt_int(p.series_position)?,
        opt_int(p.word_goal)?,
    ])
}

impl D1Store {
    /// `save_post` with `deliveries` queued in the same batch (built by
    /// `webhooks::post_write_deliveries`): the post change and its webhook event commit
    /// together. A save that writes nothing (a replay, a refusal) queues nothing.
    ///
    /// # Errors
    ///
    /// As `save_post`; on any error nothing was written or queued.
    pub async fn save_post_queued(
        &self,
        input: SavePost,
        deliveries: &[PostDelivery],
    ) -> Result<Saved> {
        self.save_post_impl(input, deliveries, true).await
    }

    /// `one_address`: while multilang is off the write also checks, in its own batch, that no
    /// other group's live post holds the slug (issue #304). The API's saves ask for it; the
    /// store's own `save_post` does not, so the shared contract can keep two groups at a slug.
    pub(super) async fn save_post_impl(
        &self,
        input: SavePost,
        deliveries: &[PostDelivery],
        one_address: bool,
    ) -> Result<Saved> {
        if input.status == PostStatus::Trashed {
            return Err(invalid("save_post cannot trash; use trash_post"));
        }
        if matches!(input.status, PostStatus::Scheduled | PostStatus::Published)
            && input.published_at.is_none()
        {
            return Err(invalid(format!(
                "a {} post needs published_at",
                input.status.as_str()
            )));
        }
        let (id, expected) = match (input.id, input.expected_version) {
            (None, None) => return self.insert_post(&input, deliveries, one_address).await,
            (None, Some(_)) => return Err(invalid("a new post has no version to expect")),
            (Some(id), None) => {
                return Err(invalid(format!(
                    "updating post {} needs the version it edited",
                    id.0
                )));
            }
            (Some(id), Some(v)) => (id, v),
        };
        // Read, then write with a guard that the row is still what was read. If another
        // request changed it in between, its write moved the version, so the re-read
        // returns `Conflict` (or the error the row now calls for): a version mismatch is
        // never retried into success.
        for _ in 0..GUARD_RETRIES {
            let old = self.read_old(id).await?;
            if old.version != expected {
                // The same save again (its answer was lost): nothing to write. One more
                // query, only on this path.
                if input.matches(&self.get_post(id).await?) {
                    return Ok(Saved { id, wrote: false });
                }
                return Err(stale_version(id, old.version, expected));
            }
            match self
                .update_post(&input, id, &old, deliveries, one_address)
                .await
            {
                Ok(()) => return Ok(Saved { id, wrote: true }),
                Err(Failure::Guard) => {
                    // A version race re-reads and ends in `Conflict`; a slug taken meanwhile
                    // would fire again every time, so it is told apart here.
                    // The write rolled back, so the group still holds its old kinds.
                    if let Some(probe) = slug_probe_if_moved(&input, id, &old)
                        .map(|p| SlugProbe {
                            kind: if p.kind == old.kind { p.kind } else { ANY_KIND },
                            ..p
                        })
                        .filter(|_| one_address)
                        && let Some(e) = self.slug_refusal(probe).await?
                    {
                        return Err(e);
                    }
                }
                Err(Failure::Error(e)) => return Err(e),
            }
        }
        Err(changed_concurrently("save_post"))
    }

    // 1 query.
    async fn read_old(&self, id: PostId) -> Result<Old> {
        let s = self.stmt(
            "save_post_old",
            "SELECT version, status, lang, slug, kind, translation_group FROM posts WHERE id = ?",
            &[bound(id.0)],
        )?;
        let mut r = self.row(s).await?.ok_or_else(|| post_not_found(id))?;
        let old = Old {
            version: r.int()?,
            status: r.code("post status", PostStatus::parse)?,
            lang: r.text()?,
            slug: r.text()?,
            kind: r.text()?,
            group: r.int()?,
        };
        if old.status == PostStatus::Trashed {
            return Err(invalid(format!(
                "post {} is trashed; restore it first",
                id.0
            )));
        }
        Ok(old)
    }

    async fn insert_post(
        &self,
        p: &SavePost,
        deliveries: &[PostDelivery],
        one_address: bool,
    ) -> Result<Saved> {
        let mut stmts = Vec::new();
        if let Some(g) = p.translation_group {
            // A group is the id of its first post; it exists while any post has it. It holds one
            // kind (#911): a kind change that landed since the caller read it refuses the insert.
            stmts.push(guard(
                self,
                "save_post_group",
                "EXISTS (SELECT 1 FROM posts WHERE translation_group = ? AND kind = ?)",
                &[bound(g.0), text(p.kind.as_str())],
            )?);
        }
        // Off: no other group's live post at this slug, checked in the write itself.
        if let Some(probe) = live_probe(p, 0, p.translation_group.map_or(0, |g| g.0))
            && one_address
        {
            stmts.push(self.slug_free_guard(probe)?);
        }
        let insert_at = stmts.len();
        let mut params = vec![
            opt_int(p.translation_group.map(|g| g.0))?,
            int(NO_GROUP_YET)?,
        ];
        params.extend(post_values(p)?);
        params.extend([int(p.now)?, int(p.now)?]);
        params.push(p.client_id.as_deref().map_or(JsValue::NULL, text));
        stmts.push(self.stmt(
            "save_post_insert",
            "INSERT INTO posts (translation_group, kind, lang, slug, status, trashed_from, \
             published_at, author_id, title, markdown, html, toc_json, excerpt, excerpt_auto, \
             word_count, reading_minutes, pinned, comments_enabled, cover_media_id, series_id, \
             series_position, word_goal, created_at, updated_at, client_id) \
             VALUES (COALESCE(?, ?), ?, ?, ?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
             ?, ?, ?, ?, ?) RETURNING id",
            &params,
        )?);
        // Right after the insert it rides with (`queue_stmt`).
        let key = new_post_key(p);
        stmts.extend(queue_stmt(self, deliveries, Some((NEW_POST_ID, &key)))?);
        if p.translation_group.is_none() {
            // A new group is the new post's own id, known only after the INSERT.
            let mut params = vec![int(NO_GROUP_YET)?];
            params.extend(new_post_key(p));
            stmts.push(self.stmt(
                "save_post_new_group",
                "UPDATE posts SET translation_group = id \
                 WHERE translation_group = ? AND lang = ? AND slug = ?",
                &params,
            )?);
        }
        self.linked_rows(&mut stmts, p, NEW_POST_ID, &new_post_key(p))?;
        match self.batch_guarded("save_post", stmts).await {
            Ok(results) => Self::batch_ints("save_post_insert", &results[insert_at])?
                .first()
                .and_then(|row| row.get("id").copied())
                .map(|id| Saved {
                    id: PostId(id),
                    wrote: true,
                })
                .ok_or_else(|| storage("save_post_insert", "RETURNING gave no id")),
            Err(Failure::Guard) => Err(self.insert_guard_fired(p, one_address).await),
            Err(Failure::Error(e)) => self.replayed(p, e).await,
        }
    }

    /// Why an insert's guard fired: the slug rule (told apart by asking again), else the group
    /// it joins. With no group only the slug guard can fire; if its cause is gone by now (the
    /// holder was trashed, or multilang went on) the answer is the retryable `Conflict`.
    pub(super) async fn insert_guard_fired(&self, p: &SavePost, one_address: bool) -> Error {
        let group = p.translation_group.map_or(0, |g| g.0);
        if let Some(probe) = live_probe(p, 0, group).filter(|_| one_address) {
            match self.slug_refusal(probe).await {
                Ok(None) => {}
                Ok(Some(e)) | Err(e) => return e,
            }
        }
        if p.translation_group.is_none() {
            worker::console_log!(
                "save_post insert: its guard fired and the cause is gone at /{}",
                p.slug
            );
            return changed_concurrently("save_post");
        }
        match self.list_translations(PostId(group)).await {
            // Named, so the API can read the group again and a client can tell it from a taken
            // language.
            Ok(rows) if !rows.is_empty() => changed_concurrently("save_post").at("translation_of"),
            _ => invalid(format!("translation group {group} does not exist")),
        }
    }

    /// A refused insert that carries a client id: if that id is stored (an earlier request,
    /// or one racing this one, won the `posts_author_client` index, or took the slug first
    /// with the same id), it is that post, not written by this save; otherwise the original
    /// error. The store reads only after a refused insert (the API's create handler looks the
    /// id up first anyway, so a race is what normally lands here).
    async fn replayed(&self, p: &SavePost, e: Error) -> Result<Saved> {
        let Some(key) = p
            .client_id
            .as_deref()
            .filter(|_| e.code == ErrorCode::Conflict)
        else {
            return Err(e);
        };
        match self.find_client_post(p.author_id, key).await? {
            Some(id) => Ok(Saved { id, wrote: false }),
            None => Err(e),
        }
    }

    /// A post's kind belongs to its whole translation group (#911): a save that changes it
    /// changes every other version in the same batch, trashed ones too, and bumps their
    /// versions so an editor still holding one cannot write the old kind back.
    fn group_kind_stmt(&self, p: &SavePost, id: PostId, old: &Old) -> Result<Option<Stmt>> {
        if p.kind.as_str() == old.kind {
            return Ok(None);
        }
        self.stmt(
            "save_post_group_kind",
            "UPDATE posts SET kind = ?, updated_at = ?, version = version + 1 \
             WHERE translation_group = ? AND id <> ? AND kind <> ?",
            &[
                text(p.kind.as_str()),
                int(p.now)?,
                bound(old.group),
                bound(id.0),
                text(p.kind.as_str()),
            ],
        )
        .map(Some)
    }

    pub(super) async fn update_post(
        &self,
        p: &SavePost,
        id: PostId,
        old: &Old,
        deliveries: &[PostDelivery],
        one_address: bool,
    ) -> std::result::Result<(), Failure> {
        let mut stmts = vec![guard(
            self,
            "save_post_unchanged",
            "EXISTS (SELECT 1 FROM posts WHERE id = ? AND version = ? AND status = ? \
             AND lang = ? AND slug = ?)",
            &[
                bound(id.0),
                bound(old.version),
                text(old.status.as_str()),
                text(&old.lang),
                text(&old.slug),
            ],
        )?];
        // Before the slug guard, which lets a post share its slug with its own group's, of its own kind.
        stmts.extend(self.group_kind_stmt(p, id, old)?);
        if let Some(probe) = slug_probe_if_moved(p, id, old).filter(|_| one_address) {
            stmts.push(self.slug_free_guard(probe)?);
        }
        let mut params = post_values(p)?;
        params.extend([int(p.now)?, bound(id.0), bound(old.version)]);
        stmts.push(self.stmt(
            "save_post_update",
            "UPDATE posts SET kind = ?, lang = ?, slug = ?, status = ?, trashed_from = NULL, \
             published_at = ?, author_id = ?, title = ?, markdown = ?, html = ?, toc_json = ?, \
             excerpt = ?, excerpt_auto = ?, word_count = ?, reading_minutes = ?, pinned = ?, \
             comments_enabled = ?, cover_media_id = ?, series_id = ?, series_position = ?, \
             word_goal = ?, updated_at = ?, version = version + 1 WHERE id = ? AND version = ?",
            &params,
        )?);
        // Right after the update it rides with (`queue_stmt`).
        stmts.extend(queue_stmt(self, deliveries, None)?);
        // Only the tags the save drops: a link deleted and inserted again would be counted
        // down and up by the triggers of migrations 0016 and 0019, rows written for nothing.
        stmts.push(self.stmt(
            "save_post_untag",
            "DELETE FROM post_tags WHERE post_id = ? \
             AND tag_id NOT IN (SELECT value FROM json_each(?))",
            &[bound(id.0), text(&tag_list(p))],
        )?);
        // Only the images the save drops, like the tags: an autosave that keeps the post's
        // images would otherwise delete and write every link again (2 rows each).
        stmts.push(self.stmt(
            "save_post_unmedia",
            "DELETE FROM post_media WHERE post_id = ? \
             AND media_id NOT IN (SELECT value FROM json_each(?))",
            &[bound(id.0), text(&media_list(p))],
        )?);
        stmts.push(self.stmt(
            "save_post_unindex",
            "DELETE FROM posts_fts WHERE rowid = ?",
            &[bound(id.0)],
        )?);
        self.linked_rows(&mut stmts, p, "?", &[bound(id.0)])?;
        let was_published = old.status == PostStatus::Published;
        let old_path = post_path(&old.lang, &old.slug);
        let new_path = post_path(&p.lang, &p.slug);
        if was_published && old_path != new_path {
            let lang = site_lang(self).await?;
            stmts.extend(put_redirect_stmts(
                self, &lang, &old_path, &new_path, p.now,
            )?);
        }
        self.batch_guarded("save_post", stmts).await.map(drop)
    }

    /// Tags, body media, search row, revision and the redirect from the new path. `id_sql`
    /// is the post id as SQL (a parameter or [`NEW_POST_ID`]) with its parameters.
    fn linked_rows(
        &self,
        stmts: &mut Vec<Stmt>,
        p: &SavePost,
        id_sql: &str,
        id_params: &[JsValue],
    ) -> Result<()> {
        if !p.tag_ids.is_empty() {
            // One JSON array parameter, so a post with many tags stays under D1's
            // parameter limit; the ids are numbers we format, never user text.
            let mut params = id_params.to_vec();
            params.push(text(&tag_list(p)));
            // A tag the post keeps is already linked (the untag above spared it): only its
            // position may change.
            stmts.push(self.stmt("save_post_tags", &save_tags_sql(id_sql), &params)?);
        }
        if !p.media_ids.is_empty() {
            // Same shape as the tags; an unknown id fails the media FK (InvalidInput).
            let mut params = id_params.to_vec();
            params.push(text(&media_list(p)));
            stmts.push(self.stmt(
                "save_post_media",
                &format!(
                    "INSERT INTO post_media (post_id, media_id) \
                     SELECT DISTINCT {id_sql}, value FROM json_each(?) WHERE true \
                     ON CONFLICT (post_id, media_id) DO NOTHING"
                ),
                &params,
            )?);
        }
        let mut params = id_params.to_vec();
        params.extend([
            text(&search::fold(&p.title)),
            text(&search::fold(&p.search_text)),
        ]);
        stmts.push(self.stmt(
            "save_post_index",
            &format!("INSERT INTO posts_fts (rowid, title, body) VALUES ({id_sql}, ?, ?)"),
            &params,
        )?);
        if let Some(r) = p.revision {
            let mut params = id_params.to_vec();
            params.extend([
                opt_int(r.author_id.map(|u| u.0))?,
                text(&p.title),
                text(&p.markdown),
                int(r.created_at)?,
            ]);
            stmts.push(self.stmt(
                "save_post_revision",
                &format!(
                    "INSERT INTO revisions (post_id, author_id, title, markdown, created_at) \
                     VALUES ({id_sql}, ?, ?, ?, ?)"
                ),
                &params,
            )?);
            // A new post has one revision: nothing to prune.
            if p.id.is_some() {
                let mut params = id_params.to_vec();
                params.extend(id_params.iter().cloned());
                params.push(bound(KEEP_REVISIONS));
                stmts.push(self.stmt(
                    "save_post_prune_revisions",
                    &prune_revisions_sql(id_sql),
                    &params,
                )?);
            }
        }
        if p.status == PostStatus::Published {
            // A live path must not redirect away; a draft keeps the old URL working. Rows
            // are keyed by the encoded path.
            let slug = plumblog_model::slug::encode_path(&p.slug);
            stmts.push(self.stmt(
                "save_post_take_path",
                &format!(
                    "DELETE FROM redirects WHERE from_path IN {}",
                    live_paths_sql("?", "?")
                ),
                &[text(&p.lang), text(&slug), text(&p.lang), text(&slug)],
            )?);
        }
        Ok(())
    }
}

/// Revisions kept per post: the newest, the one just saved included. Every save that changes
/// the title or body adds one (the editor's autosave too), so without a cap a post edited for
/// a year would hold thousands, each a full copy of the Markdown. 50 covers weeks of work on
/// one post; older ones go in the same batch as the save that pushes them out.
/// docs/decisions/2026-12-03-keep-50-revisions-per-post.md.
pub const KEEP_REVISIONS: i64 = 50;

/// The revisions of post `id_sql` past the newest `?` (bind the id twice, then the count).
/// Walks `revisions_post (post_id, created_at)` from the newest: the kept ones plus what it
/// deletes, flat per save (one row at the cap, all of a backlog the first time a post that
/// had more is saved).
pub(super) fn prune_revisions_sql(id_sql: &str) -> String {
    format!(
        "DELETE FROM revisions WHERE post_id = {id_sql} AND id IN (SELECT id FROM revisions \
         WHERE post_id = {id_sql} ORDER BY created_at DESC, id DESC LIMIT -1 OFFSET ?)"
    )
}

/// The post's tag ids as a JSON array (numbers we format, never user text): one parameter, so a
/// post with many tags stays under D1's parameter limit. In the post's order, without
/// duplicates: an array index is a link's position.
fn tag_list(p: &SavePost) -> String {
    ids_json(&ordered_tag_ids(&p.tag_ids))
}

/// The post's media ids as a JSON array, like [`tag_list`].
fn media_list(p: &SavePost) -> String {
    let list: Vec<String> = p.media_ids.iter().map(|m| m.0.to_string()).collect();
    format!("[{}]", list.join(","))
}
