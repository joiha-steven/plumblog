use std::collections::BTreeSet;
use std::ops::Bound;

use plumblog_model::{CommentId, PostId, Result};

use super::{MemoryStore, invalid, next_seq, not_found};
use crate::{
    BROWSER_BULK_MAX, COUNT_CAP, Comment, CommentCounts, CommentStatus, CommentStore, Commenter,
    CommenterId, CommenterStatus, NewComment, NewCommenter, PendingWindow, QueuedComment,
    THREAD_REPLIES_MAX, ThreadsPage, page_len,
};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl CommentStore for MemoryStore {
    async fn add_comment(&self, comment: NewComment) -> Result<CommentId> {
        self.write(|s| {
            if !s.posts.contains_key(&comment.post_id) {
                return Err(invalid(format!(
                    "post {} does not exist",
                    comment.post_id.0
                )));
            }
            if let Some(parent) = comment.parent_id
                && s.comments
                    .get(&parent)
                    .is_none_or(|c| c.post_id != comment.post_id)
            {
                return Err(invalid(format!(
                    "parent comment {} is not on post {}",
                    parent.0, comment.post_id.0
                )));
            }
            if let Some(c) = comment.links.commenter_id
                && !s.commenters.contains_key(&c)
            {
                return Err(invalid(format!("commenter {} does not exist", c.0)));
            }
            if let Some(r) = comment.links.reply_to_id
                && s.comments
                    .get(&r)
                    .is_none_or(|c| c.post_id != comment.post_id)
            {
                return Err(invalid(format!(
                    "reply target {} is not on post {}",
                    r.0, comment.post_id.0
                )));
            }
            let id = CommentId(next_seq(&mut s.seq.comments));
            if comment.status == CommentStatus::Approved {
                s.bump();
            }
            s.comments.insert(
                id,
                Comment {
                    id,
                    post_id: comment.post_id,
                    parent_id: comment.parent_id,
                    author_name: comment.author_name,
                    body: comment.body,
                    body_html: comment.body_html,
                    status: comment.status,
                    created_at: comment.created_at,
                    links: comment.links,
                    edited_at: None,
                    edit_locked: false,
                },
            );
            Ok(id)
        })
    }

    async fn get_comment(&self, id: CommentId) -> Result<Comment> {
        self.read(|s| s.comments.get(&id).cloned())
            .ok_or_else(|| not_found("comment", id.0))
    }

    async fn latest_comments(
        &self,
        post: PostId,
        status: CommentStatus,
        limit: u32,
        skip: u32,
    ) -> Result<(Vec<Comment>, bool)> {
        let mut rows = self.list_comments(post, status).await?;
        let keep = page_len(limit);
        rows.truncate(rows.len().saturating_sub(skip as usize));
        let more = rows.len() > keep;
        rows.drain(..rows.len().saturating_sub(keep));
        Ok((rows, more))
    }

    async fn comments_by_id(
        &self,
        after: Option<CommentId>,
        limit: u32,
    ) -> Result<(Vec<Comment>, bool)> {
        let keep = page_len(limit);
        let from = after.map_or(Bound::Unbounded, Bound::Excluded);
        let mut rows: Vec<Comment> = self.read(|s| {
            s.comments
                .range((from, Bound::Unbounded))
                .take(keep + 1)
                .map(|(_, c)| c.clone())
                .collect()
        });
        let more = rows.len() > keep;
        rows.truncate(keep);
        Ok((rows, more))
    }

    async fn list_comments(&self, post: PostId, status: CommentStatus) -> Result<Vec<Comment>> {
        Ok(self.read(|s| {
            let mut rows: Vec<Comment> = s
                .comments
                .values()
                .filter(|c| c.post_id == post && c.status == status)
                .cloned()
                .collect();
            rows.sort_by_key(|c| (c.created_at, c.id));
            rows
        }))
    }

    async fn own_comments(&self, post: PostId, commenter: CommenterId) -> Result<Vec<Comment>> {
        Ok(self.read(|s| {
            let mut rows: Vec<Comment> = s
                .comments
                .values()
                .filter(|c| c.post_id == post && c.links.commenter_id == Some(commenter))
                .filter(|c| matches!(c.status, CommentStatus::Pending | CommentStatus::Approved))
                .cloned()
                .collect();
            rows.sort_by_key(|c| (c.created_at, c.id));
            rows.truncate(crate::comments::OWN_MAX as usize);
            rows
        }))
    }

    async fn list_comments_by_status(
        &self,
        status: CommentStatus,
        after: Option<(i64, CommentId)>,
        limit: u32,
    ) -> Result<(Vec<QueuedComment>, bool)> {
        let keep = page_len(limit);
        let mut rows: Vec<QueuedComment> = self.read(|s| {
            let mut rows: Vec<&Comment> = s
                .comments
                .values()
                .filter(|c| c.status == status)
                .filter(|c| after.is_none_or(|a| (c.created_at, c.id) > a))
                .collect();
            rows.sort_by_key(|c| (c.created_at, c.id));
            rows.into_iter()
                .take(keep + 1)
                .filter_map(|c| {
                    // Comments go with their post (FK cascade), so the post is always there.
                    let p = s.posts.get(&c.post_id)?;
                    Some(QueuedComment {
                        comment: c.clone(),
                        post_lang: p.lang.clone(),
                        post_slug: p.slug.clone(),
                        post_title: p.title.clone(),
                        post_status: p.status,
                    })
                })
                .collect()
        });
        let more = rows.len() > keep;
        rows.truncate(keep);
        Ok((rows, more))
    }

    async fn newest_pending(&self) -> Result<CommentId> {
        Ok(self.read(|s| {
            s.comments
                .values()
                .filter(|c| c.status == CommentStatus::Pending)
                .map(|c| c.id)
                .max()
                .unwrap_or(CommentId(0))
        }))
    }

    async fn pending_after(&self, after: CommentId, limit: u32) -> Result<PendingWindow> {
        Ok(self.read(|s| {
            let mut pending: Vec<&Comment> = s
                .comments
                .values()
                .filter(|c| c.status == CommentStatus::Pending)
                .collect();
            pending.sort_by_key(|c| c.id);
            let waiting = u32::try_from(
                pending
                    .len()
                    .min(usize::try_from(COUNT_CAP).unwrap_or(usize::MAX)),
            )
            .unwrap_or(u32::MAX);
            let items: Vec<QueuedComment> = pending
                .into_iter()
                .filter(|c| c.id > after)
                .take(page_len(limit))
                .filter_map(|c| {
                    let p = s.posts.get(&c.post_id)?;
                    Some(QueuedComment {
                        comment: c.clone(),
                        post_lang: p.lang.clone(),
                        post_slug: p.slug.clone(),
                        post_title: p.title.clone(),
                        post_status: p.status,
                    })
                })
                .collect();
            let waiting = if items.is_empty() { 0 } else { waiting };
            PendingWindow { items, waiting }
        }))
    }

    async fn list_threads(
        &self,
        status: CommentStatus,
        after: Option<(i64, CommentId)>,
        limit: u32,
    ) -> Result<ThreadsPage> {
        let keep = page_len(limit);
        Ok(self.read(|s| {
            let root = |c: &Comment| c.parent_id.unwrap_or(c.id);
            let key = |c: &Comment| (c.created_at, c.id);
            // A thread's first comment with the status opens it; later ones do not.
            let mut firsts: Vec<&Comment> = s
                .comments
                .values()
                .filter(|c| c.status == status)
                .filter(|c| {
                    !s.comments
                        .values()
                        .any(|e| e.status == status && root(e) == root(c) && key(e) < key(c))
                })
                .filter(|c| after.is_none_or(|a| key(c) > a))
                .collect();
            firsts.sort_by_key(|c| key(c));
            let more = firsts.len() > keep;
            firsts.truncate(keep);
            let next = more.then(|| firsts.last().map(|c| key(c))).flatten();
            let mut comments = Vec::new();
            let mut truncated = Vec::new();
            for first in &firsts {
                let id = root(first);
                let mut thread: Vec<&Comment> =
                    s.comments.values().filter(|c| root(c) == id).collect();
                thread.sort_by_key(|c| key(c));
                if thread.len() > THREAD_REPLIES_MAX + 1 {
                    thread.truncate(THREAD_REPLIES_MAX + 1);
                    truncated.push(id);
                }
                for c in thread {
                    if let Some(p) = s.posts.get(&c.post_id) {
                        comments.push(QueuedComment {
                            comment: c.clone(),
                            post_lang: p.lang.clone(),
                            post_slug: p.slug.clone(),
                            post_title: p.title.clone(),
                            post_status: p.status,
                        });
                    }
                }
            }
            ThreadsPage {
                comments,
                next,
                truncated,
            }
        }))
    }

    async fn count_comments_by_status(&self) -> Result<CommentCounts> {
        Ok(self.read(|s| {
            let mut counts = CommentCounts::default();
            for c in s.comments.values() {
                counts.add(c.status, 1);
            }
            counts
        }))
    }

    async fn set_comment_status(&self, id: CommentId, status: CommentStatus) -> Result<()> {
        self.write(|s| {
            let c = s
                .comments
                .get_mut(&id)
                .ok_or_else(|| not_found("comment", id.0))?;
            let visible = c.status == CommentStatus::Approved || status == CommentStatus::Approved;
            // Approving a comment that was not shown closes its author's edit window for good.
            if c.status != CommentStatus::Approved && status == CommentStatus::Approved {
                c.edit_locked = true;
            }
            c.status = status;
            if visible {
                s.bump();
            }
            Ok(())
        })
    }

    async fn trash_comment_if_open(&self, id: CommentId) -> Result<()> {
        self.write(|s| {
            let c = s
                .comments
                .get_mut(&id)
                .ok_or_else(|| not_found("comment", id.0))?;
            if c.edit_locked
                || !matches!(c.status, CommentStatus::Pending | CommentStatus::Approved)
            {
                return Err(plumblog_model::Error::new(
                    plumblog_model::ErrorCode::CommentsClosed,
                    "edit window closed",
                ));
            }
            let was_shown = c.status == CommentStatus::Approved;
            c.status = CommentStatus::Trashed;
            if was_shown {
                s.bump();
            }
            Ok(())
        })
    }

    async fn delete_comment(&self, id: CommentId) -> Result<()> {
        self.write(|s| {
            if !s.comments.contains_key(&id) {
                return Err(not_found("comment", id.0));
            }
            // parent_id is ON DELETE CASCADE, so replies at any depth go too.
            let mut doomed = BTreeSet::from([id]);
            loop {
                let more: Vec<CommentId> = s
                    .comments
                    .values()
                    .filter(|c| !doomed.contains(&c.id))
                    .filter(|c| c.parent_id.is_some_and(|p| doomed.contains(&p)))
                    .map(|c| c.id)
                    .collect();
                if more.is_empty() {
                    break;
                }
                doomed.extend(more);
            }
            let approved = doomed
                .iter()
                .any(|d| s.comments[d].status == CommentStatus::Approved);
            s.comments.retain(|k, _| !doomed.contains(k));
            if approved {
                s.bump();
            }
            Ok(())
        })
    }
    async fn add_commenter(&self, c: NewCommenter) -> Result<Commenter> {
        self.write(|s| {
            if s.commenters.values().any(|x| x.key_hash == c.key_hash) {
                return Err(invalid("commenter key hash is taken"));
            }
            let id = CommenterId(next_seq(&mut s.seq.commenters));
            let commenter = Commenter {
                id,
                key_hash: c.key_hash,
                name: c.name,
                status: CommenterStatus::New,
                created_at: c.created_at,
            };
            s.commenters.insert(id, commenter.clone());
            Ok(commenter)
        })
    }

    async fn commenter_by_key_hash(&self, key_hash: &str) -> Result<Option<Commenter>> {
        Ok(self.read(|s| {
            s.commenters
                .values()
                .find(|c| c.key_hash == key_hash)
                .cloned()
        }))
    }

    async fn set_commenter_status(&self, id: CommenterId, status: CommenterStatus) -> Result<()> {
        self.write(|s| {
            s.commenters
                .get_mut(&id)
                .ok_or_else(|| not_found("commenter", id.0))?
                .status = status;
            Ok(())
        })
    }

    async fn commenter(&self, id: CommenterId) -> Result<Commenter> {
        self.read(|s| {
            s.commenters
                .get(&id)
                .cloned()
                .ok_or_else(|| not_found("commenter", id.0))
        })
    }

    async fn count_pending_of(&self, id: CommenterId) -> Result<u32> {
        let cap = usize::try_from(BROWSER_BULK_MAX).unwrap_or(usize::MAX) + 1;
        self.read(|s| {
            let n = s
                .comments
                .values()
                .filter(|c| c.links.commenter_id == Some(id) && c.status == CommentStatus::Pending)
                .take(cap)
                .count();
            Ok(u32::try_from(n).unwrap_or(u32::MAX))
        })
    }

    async fn move_pending_of(&self, id: CommenterId, to: CommentStatus, limit: u32) -> Result<u32> {
        self.write(|s| {
            let mut mine: Vec<(i64, CommentId)> = s
                .comments
                .values()
                .filter(|c| c.links.commenter_id == Some(id) && c.status == CommentStatus::Pending)
                .map(|c| (c.created_at, c.id))
                .collect();
            mine.sort_unstable();
            mine.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            for (_, cid) in &mine {
                if let Some(c) = s.comments.get_mut(cid) {
                    c.status = to;
                    c.edit_locked |= to == CommentStatus::Approved;
                }
            }
            if to == CommentStatus::Approved && !mine.is_empty() {
                s.bump();
            }
            Ok(u32::try_from(mine.len()).unwrap_or(u32::MAX))
        })
    }

    async fn trust_commenter_if_new(&self, id: CommenterId) -> Result<()> {
        self.write(|s| {
            if let Some(c) = s.commenters.get_mut(&id)
                && c.status == CommenterStatus::New
            {
                c.status = CommenterStatus::Trusted;
            }
            Ok(())
        })
    }

    async fn edit_comment(
        &self,
        id: CommentId,
        body: &str,
        body_html: &str,
        edited_at: i64,
    ) -> Result<()> {
        self.write(|s| {
            let c = s
                .comments
                .get_mut(&id)
                .ok_or_else(|| not_found("comment", id.0))?;
            if c.edit_locked
                || !matches!(c.status, CommentStatus::Pending | CommentStatus::Approved)
            {
                return Err(plumblog_model::Error::new(
                    plumblog_model::ErrorCode::CommentsClosed,
                    "edit window closed",
                ));
            }
            let approved = c.status == CommentStatus::Approved;
            body.clone_into(&mut c.body);
            c.body_html = Some(body_html.to_owned());
            c.edited_at = Some(edited_at);
            if approved {
                // `edited_at` is watched too, so an edit always changes what readers see.
                s.bump();
            }
            Ok(())
        })
    }
}
