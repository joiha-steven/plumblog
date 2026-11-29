//! Comment moderation (issue #179): the queue by status, counts per status, and approve,
//! spam, trash or delete. Every change goes through `plumblog_store::comment::moderate`, so
//! the `comment.moderated` entry is written and the content version bumps when readers see
//! a difference (an approved comment shows on the post page at once).

use plumblog_auth::base64url;
use plumblog_markdown::render_comment;
use plumblog_model::{CommentId, ErrorCode, Result};
use plumblog_store::comment::moderate;
use plumblog_store::{Actor, CommentStatus, CommentStore, Moderation, PostStatus, QueuedComment};
use plumblog_syslog::Scope;

use super::Input;
use super::export::{invalid, limit};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Principal, Reply};

const STATUSES: &str = "pending, approved, spam or trashed";

fn status(input: &Input) -> Result<CommentStatus> {
    match input.str("status") {
        None => Ok(CommentStatus::Pending),
        Some(s) => CommentStatus::parse(s).ok_or_else(|| invalid("status", STATUSES)),
    }
}

/// The `(created_at, id)` of the last comment of the previous page, from `cursor`.
fn after(input: &Input) -> Result<Option<(i64, CommentId)>> {
    let Some(text) = input.str("cursor") else {
        return Ok(None);
    };
    let bad = || invalid("cursor", "not a cursor of this listing");
    let raw = String::from_utf8(base64url::decode(text).ok_or_else(bad)?).map_err(|_| bad())?;
    let (at, id) = raw.split_once(':').ok_or_else(bad)?;
    let at: i64 = at.parse().map_err(|_| bad())?;
    let id: i64 = id.parse().map_err(|_| bad())?;
    if id <= 0 {
        return Err(bad());
    }
    Ok(Some((at, CommentId(id))))
}

fn cursor(at: i64, id: CommentId) -> String {
    base64url::encode(format!("{at}:{}", id.0).as_bytes())
}

/// Key for key as `shape::COMMENT_QUEUE_ITEM`.
fn item_json(q: &QueuedComment, url: Option<String>) -> String {
    let c = &q.comment;
    // Rows from before migration 0004 have no stored HTML: render them as the page does.
    let html = c
        .body_html
        .clone()
        .unwrap_or_else(|| render_comment(&c.body).html);
    object(&[
        ("id", Out::Int(c.id.0)),
        ("post_id", Out::Int(c.post_id.0)),
        ("post_title", Out::Str(q.post_title.clone())),
        ("post_status", Out::Str(q.post_status.as_str().to_owned())),
        ("post_url", url.map_or(Out::Null, Out::Str)),
        ("author_name", Out::Str(c.author_name.clone())),
        ("body_html", Out::Str(html)),
        ("status", Out::Str(c.status.as_str().to_owned())),
        ("created_at", Out::Int(c.created_at)),
    ])
}

/// `GET /api/v1/comments/queue`: one status, oldest first. 2 queries: the page (posts
/// joined) and the settings the public URLs need.
pub async fn queue(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let status = status(input)?;
    let n = limit(input)?;
    let after = after(input)?;
    let (rows, more) = ctx.store.list_comments_by_status(status, after, n).await?;
    // A failed read fails the page: a moderator must never follow a placeholder link.
    let urls = crate::pages::try_post_urls(&ctx.store).await.map_err(|e| {
        worker::console_error!(
            "[{}] comment.queue: settings unreadable for post URLs: {e}",
            ctx.request_id.as_str()
        );
        e
    })?;
    let items: Vec<String> = rows
        .iter()
        .map(|q| {
            // Only a published post has a page readers (and the moderator) can open.
            let url = (q.post_status == PostStatus::Published)
                .then(|| urls.url(&q.post_lang, &q.post_slug));
            item_json(q, url)
        })
        .collect();
    let next = match rows.last() {
        Some(q) if more => Out::Str(cursor(q.comment.created_at, q.comment.id)),
        _ => Out::Null,
    };
    Ok(Reply::json(
        200,
        object(&[
            ("comments", Out::Raw(format!("[{}]", items.join(",")))),
            ("next_cursor", next),
        ]),
    ))
}

/// `GET /api/v1/comments/counts`: every status, always all four keys, each at most `cap`; a
/// count equal to `cap` means "that many or more" (the poll must not read every comment).
pub async fn counts(ctx: &Ctx) -> Result<Reply> {
    let c = ctx.store.count_comments_by_status().await?;
    Ok(Reply::json(
        200,
        object(&[
            ("pending", Out::Int(c.pending)),
            ("approved", Out::Int(c.approved)),
            ("spam", Out::Int(c.spam)),
            ("trashed", Out::Int(c.trashed)),
            ("cap", Out::Int(plumblog_store::COUNT_CAP)),
        ]),
    ))
}

/// What `PUT /api/v1/comments/{id}/status` may set. `pending` is refused: nothing sends a
/// comment back to the queue.
fn action(status: &str) -> Result<Moderation> {
    match CommentStatus::parse(status) {
        Some(CommentStatus::Approved) => Ok(Moderation::Approve),
        Some(CommentStatus::Spam) => Ok(Moderation::Spam),
        Some(CommentStatus::Trashed) => Ok(Moderation::Trash),
        _ => Err(invalid("status", "approved, spam or trashed")),
    }
}

async fn run(ctx: &Ctx, p: &Principal, id: CommentId, action: Moderation) -> Result<Reply> {
    let user = p.user()?;
    let scope = Scope::new(ctx.request_id.clone(), Some(user.id));
    let now = u64::try_from(ctx.now).unwrap_or(0);
    let report = |m: &str| worker::console_error!("[{}] {m}", ctx.request_id.as_str());
    let actor = Actor {
        id: user.id,
        role: user.role,
    };
    moderate(&ctx.store, &scope, Some(actor), id, action, now, report)
        .await
        .map_err(|e| {
            if e.code != ErrorCode::NotFound {
                worker::console_error!(
                    "[{}] comment.moderate {} {} failed: {e}",
                    ctx.request_id.as_str(),
                    id.0,
                    action.as_str()
                );
            }
            e
        })?;
    Ok(Reply::empty())
}

/// `PUT /api/v1/comments/{id}/status` `{status}`: 204.
pub async fn set_status(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let action = action(input.str("status").unwrap_or_default())?;
    run(ctx, p, CommentId(input.id()), action).await
}

/// `DELETE /api/v1/comments/{id}`: 204; replies go too.
pub async fn delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    run(ctx, p, CommentId(input.id()), Moderation::Delete).await
}

#[cfg(test)]
mod tests {
    use super::{action, cursor};
    use plumblog_auth::base64url;
    use plumblog_model::{CommentId, ErrorCode};
    use plumblog_store::Moderation;

    #[test]
    fn only_the_three_moderator_statuses_are_settable() {
        assert_eq!(action("approved").unwrap(), Moderation::Approve);
        assert_eq!(action("spam").unwrap(), Moderation::Spam);
        assert_eq!(action("trashed").unwrap(), Moderation::Trash);
        for bad in ["pending", "deleted", "Approved", "", "approve"] {
            let e = action(bad).unwrap_err();
            assert_eq!(e.code, ErrorCode::InvalidInput, "{bad}");
            assert_eq!(e.field.as_deref(), Some("status"), "{bad}");
        }
    }

    #[test]
    fn cursor_is_created_at_and_id() {
        let c = cursor(1_700_000_000_000, CommentId(42));
        assert_eq!(
            String::from_utf8(base64url::decode(&c).unwrap()).unwrap(),
            "1700000000000:42"
        );
    }
}
