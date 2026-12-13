//! The comment reads a plugin server part may make (`plugin_events`): approved comments only,
//! as the reader page shows them. Here because comment SQL lives in the comment module.

use plumblog_model::Result;
use plumblog_model::plugin_server::{Comment, CommentRef};

use crate::d1::{D1Store, bound};

/// Approved comments of `post`, oldest first, after comment id `after`; `n` + 1 rows read.
/// Only what the reader page prints: the shown name, the sanitized HTML, times and links.
/// 1 query, on the `comments_post` index.
pub async fn list_comments(
    store: &D1Store,
    post: i64,
    after: Option<(i64, i64)>,
    n: u32,
) -> Result<Vec<Comment>> {
    let (at, id) = after.unwrap_or((i64::MIN, i64::MIN));
    let s = store.stmt(
        "plugin_comments_list",
        "SELECT id, post_id, author_name, body, body_html, created_at, parent_id FROM comments \
         WHERE post_id = ?1 AND status = 'approved' \
         AND (created_at > ?2 OR (created_at = ?2 AND id > ?3)) \
         ORDER BY created_at, id LIMIT ?4",
        &[
            bound(post),
            bound(at),
            bound(id),
            crate::plugin_events::store::probe(n),
        ],
    )?;
    let mut out = Vec::new();
    for mut r in store.rows(s).await? {
        let id = r.int()?;
        let post_id = r.int()?;
        let author = r.text()?;
        let body = r.text()?;
        // Rows from before body_html existed are rendered as their page renders them.
        let html = r
            .opt_text()?
            .unwrap_or_else(|| plumblog_markdown::render_comment(&body).html);
        out.push(Comment {
            id,
            post_id,
            author,
            html,
            created_at: r.int()?,
            parent_id: r.opt_int()?,
        });
    }
    Ok(out)
}

/// The comment as an event names it, if it is approved on a published post. 1 query.
pub async fn approved_comment(store: &D1Store, id: i64) -> Result<Option<CommentRef>> {
    let s = store.stmt(
        "plugin_comment_approved",
        "SELECT c.id, c.post_id, c.created_at FROM comments c JOIN posts p ON p.id = c.post_id \
         WHERE c.id = ? AND c.status = 'approved' AND p.kind = 'post' AND p.status = 'published'",
        &[bound(id)],
    )?;
    let Some(mut r) = store.rows(s).await?.pop() else {
        return Ok(None);
    };
    Ok(Some(CommentRef {
        id: r.int()?,
        post_id: r.int()?,
        created_at: r.int()?,
    }))
}
