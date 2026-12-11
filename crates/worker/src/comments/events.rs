//! The outbox of comment events (migration 0046): a trigger leaves one row when a comment
//! becomes visible while a webhook listens for `comment.approved` or `comment.replied`; the
//! cron reads the rows here and queues their deliveries with the rows' deletion in one batch
//! (`webhooks::comment_events`). Comment SQL stays in this module (scripts/check-comments-boundary).

use plumblog_model::Result;
use plumblog_store::{CommentStatus, NewDelivery};

use crate::d1::{D1Store, bound, int, limit, text};

/// One outbox row with what its event needs, read in one query. A comment trashed or deleted
/// since (`status` not `approved`, or gone) has nothing to announce: its row is only dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EventRow {
    pub event_id: i64,
    pub comment_id: i64,
    pub approved_at_ms: i64,
    /// `None` when the comment no longer exists.
    pub visible: Option<Visible>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Visible {
    pub author: String,
    pub body: String,
    pub post_lang: String,
    pub post_slug: String,
    pub post_title: String,
    /// The comment answered (`reply_to_id`, else the thread root) and its author, when it is one.
    pub answered: Option<(i64, String)>,
}

/// The oldest rows first. LEFT JOINs: a deleted comment or post still yields its row, so it is
/// deleted with the batch instead of staying forever. A post that is not published has no page.
pub(super) const EVENT_ROWS_SQL: &str = "SELECT e.id, e.comment_id, e.created_at, c.status, c.author_name, c.body, \
     p.lang, p.slug, p.title, a.id, a.author_name \
     FROM comment_events e \
     LEFT JOIN comments c ON c.id = e.comment_id \
     LEFT JOIN posts p ON p.id = c.post_id AND p.status = 'published' \
     LEFT JOIN comments a ON a.id = COALESCE(c.reply_to_id, c.parent_id) AND a.status = 'approved' \
     ORDER BY e.id LIMIT ?1";

impl D1Store {
    // 1 query.
    pub(crate) async fn comment_event_rows(&self, n: u32) -> Result<Vec<EventRow>> {
        let s = self.stmt("comment_event_rows", EVENT_ROWS_SQL, &[limit(n)])?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                let event_id = r.int()?;
                let comment_id = r.int()?;
                let approved_at_ms = r.int()?;
                let status = r.opt_text()?;
                let author = r.opt_text()?;
                let body = r.opt_text()?;
                let lang = r.opt_text()?;
                let slug = r.opt_text()?;
                let title = r.opt_text()?;
                let answered_id = r.opt_int()?;
                let answered_author = r.opt_text()?;
                let approved = status.as_deref().and_then(CommentStatus::parse)
                    == Some(CommentStatus::Approved);
                let visible = match (approved, author, body, lang, slug, title) {
                    (
                        true,
                        Some(author),
                        Some(body),
                        Some(post_lang),
                        Some(post_slug),
                        Some(post_title),
                    ) => Some(Visible {
                        author,
                        body,
                        post_lang,
                        post_slug,
                        post_title,
                        answered: answered_id.zip(answered_author),
                    }),
                    _ => None,
                };
                Ok(EventRow {
                    event_id,
                    comment_id,
                    approved_at_ms,
                    visible,
                })
            })
            .collect()
    }

    // 1 batch: the deliveries (each only while its webhook still exists), then the rows up to and
    // including `upto` are deleted. D1 runs a batch as one transaction, so a failure queues nothing
    // and deletes nothing, and the next run reads the same rows again. Rows a later approval adds
    // meanwhile have a higher id and stay.
    pub(crate) async fn enqueue_comment_events(
        &self,
        rows: &[NewDelivery],
        upto: i64,
    ) -> Result<u64> {
        let mut stmts = Vec::with_capacity(rows.len() + 1);
        for d in rows {
            stmts.push(self.stmt(
                "add_comment_event_delivery",
                "INSERT INTO webhook_deliveries \
                 (webhook_id, msg_id, event, payload, attempts, next_at_ms, created_at_ms) \
                 SELECT ?1, ?2, ?3, ?4, 0, ?5, ?5 WHERE EXISTS (SELECT 1 FROM webhooks WHERE id = ?1)",
                &[
                    int(d.webhook_id)?,
                    text(&d.msg_id),
                    text(&d.event),
                    text(&d.payload),
                    int(d.created_at_ms)?,
                ],
            )?);
        }
        stmts.push(self.stmt(
            "drop_comment_events",
            "DELETE FROM comment_events WHERE id <= ?1",
            &[bound(upto)],
        )?);
        let results = self.batch("enqueue_comment_events", stmts).await?;
        let mut queued = 0;
        for r in &results[..rows.len()] {
            queued += Self::changes("add_comment_event_delivery", r)?;
        }
        Ok(queued)
    }
}
