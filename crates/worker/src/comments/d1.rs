use plumblog_model::{CommentId, PostId, Result, UserId};
use plumblog_store::{
    BROWSER_BULK_MAX, Comment, CommentCounts, CommentRefs, CommentStatus, CommentStore, Commenter,
    CommenterId, CommenterStatus, NewComment, NewCommenter, PendingWindow, PostStatus,
    QueuedComment, THREAD_REPLIES_MAX, ThreadsPage,
};
use worker::wasm_bindgen::JsValue;

use super::{
    D1Store, Failure, Row, bound, guard, int, invalid, not_found, opt_int, opt_text, text,
};
use crate::comments::browser_sql::{COUNT_PENDING_OF_SQL, MOVE_PENDING_OF_SQL};
use crate::comments::notice_sql::{NEWEST_PENDING_SQL, PENDING_AFTER_SQL};
use crate::comments::thread_sql::{THREAD_COMMENTS_SQL, THREAD_FIRSTS_SQL};

pub(super) const COMMENT_COLS: &str = "id, post_id, parent_id, author_name, body, body_html, \
     status, created_at, commenter_id, author_user_id, reply_to_id, edited_at, edit_locked";

fn read_comment(r: &mut Row) -> Result<Comment> {
    Ok(Comment {
        id: CommentId(r.int()?),
        post_id: PostId(r.int()?),
        parent_id: r.opt_int()?.map(CommentId),
        author_name: r.text()?,
        body: r.text()?,
        body_html: r.opt_text()?,
        status: r.code("comment status", CommentStatus::parse)?,
        created_at: r.int()?,
        links: CommentRefs {
            commenter_id: r.opt_int()?.map(CommenterId),
            author_user_id: r.opt_int()?.map(UserId),
            reply_to_id: r.opt_int()?.map(CommentId),
        },
        edited_at: r.opt_int()?,
        edit_locked: r.int()? != 0,
    })
}

impl CommentStore for D1Store {
    async fn add_comment(&self, c: NewComment) -> Result<CommentId> {
        let mut stmts = Vec::new();
        if let Some(parent) = c.parent_id {
            // The FK only says the parent exists; it must also be on the same post.
            stmts.push(guard(
                self,
                "add_comment_parent",
                "EXISTS (SELECT 1 FROM comments WHERE id = ? AND post_id = ?)",
                &[bound(parent.0), int(c.post_id.0)?],
            )?);
        }
        if let Some(reply) = c.links.reply_to_id {
            stmts.push(guard(
                self,
                "add_comment_reply_to",
                "EXISTS (SELECT 1 FROM comments WHERE id = ? AND post_id = ?)",
                &[bound(reply.0), int(c.post_id.0)?],
            )?);
        }
        let insert_at = stmts.len();
        // A missing post fails the FK: InvalidInput.
        stmts.push(self.stmt(
            "add_comment",
            "INSERT INTO comments (post_id, parent_id, author_name, body, body_html, status, \
             created_at, commenter_id, author_user_id, reply_to_id) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                int(c.post_id.0)?,
                opt_int(c.parent_id.map(|p| p.0))?,
                text(&c.author_name),
                text(&c.body),
                opt_text(c.body_html.as_deref()),
                text(c.status.as_str()),
                int(c.created_at)?,
                opt_int(c.links.commenter_id.map(|x| x.0))?,
                opt_int(c.links.author_user_id.map(|x| x.0))?,
                opt_int(c.links.reply_to_id.map(|x| x.0))?,
            ],
        )?);
        match self.batch_guarded("add_comment", stmts).await {
            Ok(results) => Self::last_row_id("add_comment", &results[insert_at]).map(CommentId),
            Err(Failure::Guard) => Err(invalid(format!(
                "parent or reply target comment {} is not on post {}",
                c.parent_id.or(c.links.reply_to_id).map_or(0, |p| p.0),
                c.post_id.0
            ))),
            Err(Failure::Error(e)) => Err(e),
        }
    }

    // 1 query.
    async fn get_comment(&self, id: CommentId) -> Result<Comment> {
        let s = self.stmt(
            "get_comment",
            &format!("SELECT {COMMENT_COLS} FROM comments WHERE id = ?"),
            &[bound(id.0)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_comment(&mut r),
            None => Err(not_found("comment", id.0)),
        }
    }

    // 1 query (post page: the newest approved comments). Reads one row past the page to
    // know whether more exist; comments_post serves it backwards.
    async fn latest_comments(
        &self,
        post: PostId,
        status: CommentStatus,
        limit_n: u32,
        skip: u32,
    ) -> Result<(Vec<Comment>, bool)> {
        let keep = plumblog_store::page_len(limit_n);
        let s = self.stmt(
            "latest_comments",
            &format!(
                "SELECT {COMMENT_COLS} FROM comments WHERE post_id = ? AND status = ? \
                 ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?"
            ),
            &[
                bound(post.0),
                text(status.as_str()),
                bound(i64::try_from(keep).unwrap_or(0) + 1),
                bound(i64::from(skip)),
            ],
        )?;
        let mut rows = self
            .rows(s)
            .await?
            .iter_mut()
            .map(read_comment)
            .collect::<Result<Vec<_>>>()?;
        let more = rows.len() > keep;
        rows.truncate(keep);
        rows.reverse();
        Ok((rows, more))
    }

    // 1 query: a primary-key range (`reader_sql::comments_by_id`). Reads one row past the
    // page to know whether more exist.
    async fn comments_by_id(
        &self,
        after: Option<CommentId>,
        limit_n: u32,
    ) -> Result<(Vec<Comment>, bool)> {
        let keep = plumblog_store::page_len(limit_n);
        let s = self.stmt(
            "comments_by_id",
            &super::reader_sql::comments_by_id(),
            &[
                bound(after.map_or(0, |c| c.0)),
                bound(i64::try_from(keep).unwrap_or(0) + 1),
            ],
        )?;
        let mut rows = self
            .rows(s)
            .await?
            .iter_mut()
            .map(read_comment)
            .collect::<Result<Vec<_>>>()?;
        let more = rows.len() > keep;
        rows.truncate(keep);
        Ok((rows, more))
    }

    // 1 query.
    async fn list_comments(&self, post: PostId, status: CommentStatus) -> Result<Vec<Comment>> {
        let s = self.stmt(
            "list_comments",
            &format!(
                "SELECT {COMMENT_COLS} FROM comments WHERE post_id = ? AND status = ? \
                 ORDER BY created_at, id"
            ),
            &[bound(post.0), text(status.as_str())],
        )?;
        self.rows(s).await?.iter_mut().map(read_comment).collect()
    }

    // 1 query, by the partial `comments_commenter` index (plan_tests).
    async fn own_comments(&self, post: PostId, commenter: CommenterId) -> Result<Vec<Comment>> {
        let s = self.stmt(
            "own_comments",
            &format!(
                "SELECT {COMMENT_COLS} FROM comments WHERE commenter_id = ?1 AND post_id = ?2 \
                 AND status IN ('pending', 'approved') ORDER BY created_at, id LIMIT {}",
                plumblog_store::comment::OWN_MAX
            ),
            &[bound(commenter.0), bound(post.0)],
        )?;
        self.rows(s).await?.iter_mut().map(read_comment).collect()
    }

    // 1 query, by the partial `comments_pending_id` index (plan_tests).
    async fn newest_pending(&self) -> Result<CommentId> {
        let s = self.stmt("newest_pending", NEWEST_PENDING_SQL, &[])?;
        match self.row(s).await? {
            Some(mut r) => Ok(CommentId(r.opt_int()?.unwrap_or(0))),
            None => Ok(CommentId(0)),
        }
    }

    // 1 query, by the partial `comments_pending_id` index (plan_tests): the window and the count
    // of what waits come back together.
    async fn pending_after(&self, after: CommentId, limit_n: u32) -> Result<PendingWindow> {
        let keep = plumblog_store::page_len(limit_n);
        let s = self.stmt(
            "pending_after",
            PENDING_AFTER_SQL,
            &[
                bound(after.0),
                bound(i64::try_from(keep).unwrap_or(0)),
                bound(plumblog_store::COUNT_CAP),
            ],
        )?;
        let mut waiting = 0;
        let items = self
            .rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                let item = QueuedComment {
                    comment: read_comment(r)?,
                    post_lang: r.text()?,
                    post_slug: r.text()?,
                    post_title: r.text()?,
                    post_status: r.code("post status", PostStatus::parse)?,
                };
                waiting = u32::try_from(r.int()?).unwrap_or(u32::MAX);
                Ok(item)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(PendingWindow { items, waiting })
    }

    // 1 query: the post is joined, so the queue's links need no second read.
    async fn list_comments_by_status(
        &self,
        status: CommentStatus,
        after: Option<(i64, CommentId)>,
        limit_n: u32,
    ) -> Result<(Vec<QueuedComment>, bool)> {
        let keep = plumblog_store::page_len(limit_n);
        let (at, id) = match after {
            Some((at, id)) => (bound(at), bound(id.0)),
            None => (JsValue::NULL, JsValue::NULL),
        };
        let s = self.stmt(
            "list_comments_by_status",
            "SELECT c.id, c.post_id, c.parent_id, c.author_name, c.body, c.body_html, c.status, \
             c.created_at, c.commenter_id, c.author_user_id, c.reply_to_id, c.edited_at, c.edit_locked, p.lang, p.slug, p.title, p.status FROM comments c JOIN posts p ON p.id = c.post_id \
             WHERE c.status = ?1 AND (?2 IS NULL OR (c.created_at, c.id) > (?2, ?3)) \
             ORDER BY c.created_at, c.id LIMIT ?4",
            &[
                text(status.as_str()),
                at,
                id,
                bound(i64::try_from(keep).unwrap_or(0) + 1),
            ],
        )?;
        let mut rows = self
            .rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(QueuedComment {
                    comment: read_comment(r)?,
                    post_lang: r.text()?,
                    post_slug: r.text()?,
                    post_title: r.text()?,
                    post_status: r.code("post status", PostStatus::parse)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let more = rows.len() > keep;
        rows.truncate(keep);
        Ok((rows, more))
    }

    // 2 queries. The first walks `comments_status` in order and keeps a comment only when no
    // older one of its thread holds the status (the thread's first), `LIMIT n + 1`; each check is
    // one `comments_parent` or primary-key seek. The second reads the whole threads of the page
    // by seeks (the roots' ids, then `comments_parent`), with at most THREAD_REPLIES_MAX + 1
    // rows per thread.
    async fn list_threads(
        &self,
        status: CommentStatus,
        after: Option<(i64, CommentId)>,
        limit_n: u32,
    ) -> Result<ThreadsPage> {
        let keep = plumblog_store::page_len(limit_n);
        let (at, id) = match after {
            Some((at, id)) => (bound(at), bound(id.0)),
            None => (JsValue::NULL, JsValue::NULL),
        };
        let s = self.stmt(
            "list_threads_firsts",
            THREAD_FIRSTS_SQL,
            &[
                text(status.as_str()),
                at,
                id,
                bound(i64::try_from(keep).unwrap_or(0) + 1),
            ],
        )?;
        let mut firsts = Vec::new();
        for mut r in self.rows(s).await? {
            firsts.push((r.int()?, CommentId(r.int()?), CommentId(r.int()?)));
        }
        let more = firsts.len() > keep;
        firsts.truncate(keep);
        let next = if more {
            firsts.last().map(|(at, id, _)| (*at, *id))
        } else {
            None
        };
        if firsts.is_empty() {
            return Ok(ThreadsPage {
                comments: Vec::new(),
                next: None,
                truncated: Vec::new(),
            });
        }
        let roots: Vec<i64> = firsts.iter().map(|(_, _, root)| root.0).collect();
        let s = self.stmt(
            "list_threads_comments",
            THREAD_COMMENTS_SQL,
            &[
                text(&serde_json::to_string(&roots).unwrap_or_default()),
                int(i64::try_from(THREAD_REPLIES_MAX + 2).unwrap_or(i64::MAX))?,
            ],
        )?;
        let mut by_root: std::collections::HashMap<i64, Vec<QueuedComment>> =
            std::collections::HashMap::new();
        let mut truncated = Vec::new();
        for mut r in self.rows(s).await? {
            let comment = read_comment(&mut r)?;
            let queued = QueuedComment {
                post_lang: r.text()?,
                post_slug: r.text()?,
                post_title: r.text()?,
                post_status: r.code("post status", PostStatus::parse)?,
                comment,
            };
            let rn = r.int()?;
            let root = queued.comment.parent_id.unwrap_or(queued.comment.id);
            if usize::try_from(rn).unwrap_or(usize::MAX) > THREAD_REPLIES_MAX + 1 {
                if !truncated.contains(&root) {
                    truncated.push(root);
                }
                continue;
            }
            by_root.entry(root.0).or_default().push(queued);
        }
        let mut seen = std::collections::HashSet::new();
        let mut comments = Vec::new();
        for (_, _, root) in &firsts {
            if seen.insert(root.0) {
                comments.extend(by_root.remove(&root.0).unwrap_or_default());
            }
        }
        Ok(ThreadsPage {
            comments,
            next,
            truncated,
        })
    }

    // 1 query, at most COUNT_CAP index entries read per status: `comments_status` covers it.
    async fn count_comments_by_status(&self) -> Result<CommentCounts> {
        let s = self.stmt("count_comments_by_status", &count_sql(), &[])?;
        let mut counts = CommentCounts::default();
        for mut r in self.rows(s).await? {
            // An unknown status is an error, never a silently missing count.
            let status = r.code("comment status", CommentStatus::parse)?;
            counts.add(status, r.int()?);
        }
        Ok(counts)
    }

    async fn set_comment_status(&self, id: CommentId, status: CommentStatus) -> Result<()> {
        let up = self.stmt(
            "set_comment_status",
            "UPDATE comments SET status = ?1, \
             edit_locked = CASE WHEN status != 'approved' AND ?1 = 'approved' THEN 1 ELSE edit_locked END \
             WHERE id = ?2",
            &[text(status.as_str()), bound(id.0)],
        )?;
        let results = self.batch("set_comment_status", vec![up]).await?;
        if Self::changes("set_comment_status", &results[0])? == 0 {
            return Err(not_found("comment", id.0));
        }
        Ok(())
    }

    async fn trash_comment_if_open(&self, id: CommentId) -> Result<()> {
        let up = self.stmt(
            "trash_comment_if_open",
            "UPDATE comments SET status = 'trashed' WHERE id = ? \
             AND edit_locked = 0 AND status IN ('pending', 'approved')",
            &[bound(id.0)],
        )?;
        let results = self.batch("trash_comment_if_open", vec![up]).await?;
        if Self::changes("trash_comment_if_open", &results[0])? == 0 {
            // Gone, or no longer the author's to take down.
            self.get_comment(id).await?;
            return Err(plumblog_model::Error::new(
                plumblog_model::ErrorCode::CommentsClosed,
                "edit window closed",
            ));
        }
        Ok(())
    }

    async fn delete_comment(&self, id: CommentId) -> Result<()> {
        // The FK cascade on parent_id removes the replies at any depth.
        let del = self.stmt(
            "delete_comment",
            "DELETE FROM comments WHERE id = ?",
            &[bound(id.0)],
        )?;
        let results = self.batch("delete_comment", vec![del]).await?;
        if Self::changes("delete_comment", &results[0])? == 0 {
            return Err(not_found("comment", id.0));
        }
        Ok(())
    }
    // 2 statements in one batch: the guard keeps a taken hash from a silent second row.
    async fn add_commenter(&self, c: NewCommenter) -> Result<Commenter> {
        let stmts = vec![
            guard(
                self,
                "add_commenter_free",
                "NOT EXISTS (SELECT 1 FROM commenters WHERE key_hash = ?)",
                &[text(&c.key_hash)],
            )?,
            self.stmt(
                "add_commenter",
                "INSERT INTO commenters (key_hash, name, created_at) VALUES (?, ?, ?)",
                &[text(&c.key_hash), text(&c.name), int(c.created_at)?],
            )?,
        ];
        match self.batch_guarded("add_commenter", stmts).await {
            Ok(results) => {
                let id = Self::last_row_id("add_commenter", &results[1])?;
                Ok(Commenter {
                    id: CommenterId(id),
                    key_hash: c.key_hash,
                    name: c.name,
                    status: CommenterStatus::New,
                    created_at: c.created_at,
                })
            }
            Err(Failure::Guard) => Err(invalid("commenter key hash is taken")),
            Err(Failure::Error(e)) => Err(e),
        }
    }

    // 1 query: the unique index on key_hash.
    async fn commenter_by_key_hash(&self, key_hash: &str) -> Result<Option<Commenter>> {
        let s = self.stmt(
            "commenter_by_key_hash",
            "SELECT id, key_hash, name, status, created_at FROM commenters WHERE key_hash = ?",
            &[text(key_hash)],
        )?;
        let Some(mut r) = self.row(s).await? else {
            return Ok(None);
        };
        commenter_row(&mut r).map(Some)
    }

    async fn set_commenter_status(&self, id: CommenterId, status: CommenterStatus) -> Result<()> {
        let up = self.stmt(
            "set_commenter_status",
            "UPDATE commenters SET status = ? WHERE id = ?",
            &[text(status.as_str()), bound(id.0)],
        )?;
        let results = self.batch("set_commenter_status", vec![up]).await?;
        if Self::changes("set_commenter_status", &results[0])? == 0 {
            return Err(not_found("commenter", id.0));
        }
        Ok(())
    }

    async fn commenter(&self, id: CommenterId) -> Result<Commenter> {
        let s = self.stmt(
            "commenter",
            "SELECT id, key_hash, name, status, created_at FROM commenters WHERE id = ?",
            &[bound(id.0)],
        )?;
        let Some(mut r) = self.row(s).await? else {
            return Err(not_found("commenter", id.0));
        };
        commenter_row(&mut r)
    }

    async fn count_pending_of(&self, id: CommenterId) -> Result<u32> {
        // A subquery with a LIMIT, so a flood of one browser's rows is counted only up to the cap.
        let s = self.stmt(
            "count_pending_of",
            COUNT_PENDING_OF_SQL,
            &[bound(id.0), int(i64::from(BROWSER_BULK_MAX) + 1)?],
        )?;
        let n = match self.row(s).await? {
            Some(mut r) => r.int()?,
            None => 0,
        };
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }

    async fn move_pending_of(&self, id: CommenterId, to: CommentStatus, limit: u32) -> Result<u32> {
        // Only this browser's pending rows, oldest first, by id so the update seeks the primary key.
        let up = self.stmt(
            "move_pending_of",
            MOVE_PENDING_OF_SQL,
            &[text(to.as_str()), bound(id.0), int(i64::from(limit))?],
        )?;
        let moved = self.rows(up).await?.len();
        Ok(u32::try_from(moved).unwrap_or(u32::MAX))
    }

    async fn trust_commenter_if_new(&self, id: CommenterId) -> Result<()> {
        let up = self.stmt(
            "trust_commenter_if_new",
            "UPDATE commenters SET status = 'trusted' WHERE id = ? AND status = 'new'",
            &[bound(id.0)],
        )?;
        self.batch("trust_commenter_if_new", vec![up]).await?;
        Ok(())
    }

    async fn edit_comment(
        &self,
        id: CommentId,
        body: &str,
        body_html: &str,
        edited_at: i64,
    ) -> Result<()> {
        let up = self.stmt(
            "edit_comment",
            // The lock and the status are checked in the write itself: an edit that was read
            // before a moderator approved the comment cannot land after it.
            "UPDATE comments SET body = ?, body_html = ?, edited_at = ? WHERE id = ? \
             AND edit_locked = 0 AND status IN ('pending', 'approved')",
            &[text(body), text(body_html), bound(edited_at), bound(id.0)],
        )?;
        let results = self.batch("edit_comment", vec![up]).await?;
        if Self::changes("edit_comment", &results[0])? == 0 {
            // Gone, or no longer the author's to change.
            self.get_comment(id).await?;
            return Err(plumblog_model::Error::new(
                plumblog_model::ErrorCode::CommentsClosed,
                "edit window closed",
            ));
        }
        Ok(())
    }
}

/// One count per status, each over at most `COUNT_CAP` rows.
pub(crate) fn count_sql() -> String {
    ["pending", "approved", "spam", "trashed"]
        .map(|st| {
            format!(
                "SELECT '{st}', count(*) FROM \
                 (SELECT 1 FROM comments WHERE status = '{st}' LIMIT {})",
                plumblog_store::COUNT_CAP
            )
        })
        .join(" UNION ALL ")
}

/// A `commenters` row as `id, key_hash, name, status, created_at`; one body for every read of it.
fn commenter_row(r: &mut Row) -> Result<Commenter> {
    Ok(Commenter {
        id: CommenterId(r.int()?),
        key_hash: r.text()?,
        name: r.text()?,
        status: r.code("commenter status", CommenterStatus::parse)?,
        created_at: r.int()?,
    })
}
