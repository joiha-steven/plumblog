//! Comment moderation (issue #179): the queue by status, counts per status, and approve,
//! spam, trash or delete. Every change goes through `plumblog_store::comment::moderate`, so
//! the `comment.moderated` entry is written and the content version bumps when readers see
//! a difference (an approved comment shows on the post page at once).

use plumblog_auth::base64url;
use plumblog_comments::{COMMENTS_PER_WINDOW, COMMENTS_WINDOW_MS, trust::EDIT_WINDOW_MS};
use plumblog_markdown::render_comment;
use plumblog_model::{CommentId, ErrorCode, Result};
use plumblog_store::comment::{moderate, set_browser_status};
use plumblog_store::{
    Actor, BROWSER_BULK_MAX, CommentStatus, CommentStore, CommenterId, CommenterStatus, Moderation,
    PostStatus, PostStore, QueuedComment, SettingsStore, TURNSTILE_SITE_KEY,
};
use plumblog_syslog::Scope;

use super::Input;
use super::invalid;
use crate::api::body::{Out, json_string, object};
use crate::api::site;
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

/// Key for key as `shape::COMMENT_QUEUE_ITEM`. `hidden`: a stub with no body (the threads view
/// shows a spam or trashed comment of another status that way); `thread_more`: this root's
/// thread had more replies than the page carries.
fn item_json(q: &QueuedComment, url: Option<String>, hidden: bool, thread_more: bool) -> String {
    let c = &q.comment;
    // Rows from before migration 0004 have no stored HTML: render them as the page does.
    let html = if hidden {
        String::new()
    } else {
        c.body_html
            .clone()
            .unwrap_or_else(|| render_comment(&c.body).html)
    };
    object(&[
        ("id", Out::Int(c.id.0)),
        ("post_id", Out::Int(c.post_id.0)),
        ("post_title", Out::Str(q.post_title.clone())),
        ("post_status", Out::Str(q.post_status.as_str().to_owned())),
        ("post_url", url.map_or(Out::Null, Out::Str)),
        // A hidden stub carries no name either: a spam name is where the links live.
        (
            "author_name",
            Out::Str(if hidden {
                String::new()
            } else {
                c.author_name.clone()
            }),
        ),
        ("body_html", Out::Str(html)),
        ("status", Out::Str(c.status.as_str().to_owned())),
        ("created_at", Out::Int(c.created_at)),
        (
            "commenter_id",
            c.links.commenter_id.map_or(Out::Null, |i| Out::Int(i.0)),
        ),
        (
            "parent_id",
            c.parent_id.map_or(Out::Null, |i| Out::Int(i.0)),
        ),
        (
            "reply_to_id",
            c.links.reply_to_id.map_or(Out::Null, |i| Out::Int(i.0)),
        ),
        ("author", Out::Bool(c.links.author_user_id.is_some())),
        ("edited", Out::Bool(c.edited_at.is_some())),
        ("hidden", Out::Bool(hidden)),
        ("thread_more", Out::Bool(thread_more)),
    ])
}

/// `GET /api/v1/comments/queue`: one status, oldest first. 2 queries: the page (posts
/// joined) and the settings the public URLs need.
pub async fn queue(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let status = status(input)?;
    let n = input.limit()?;
    let after = after(input)?;
    let threads = match input.str("view") {
        None | Some("flat") => false,
        Some("threads") => true,
        Some(_) => return Err(invalid("view", "flat or threads")),
    };
    let (rows, next, truncated) = if threads {
        let page = ctx.store.list_threads(status, after, n).await?;
        (page.comments, page.next, page.truncated)
    } else {
        let (rows, more) = ctx.store.list_comments_by_status(status, after, n).await?;
        let next = rows
            .last()
            .filter(|_| more)
            .map(|q| (q.comment.created_at, q.comment.id));
        (rows, next, Vec::new())
    };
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
            // Only the threads view hides: there a spam or trashed comment of another status is
            // a stub, so a hidden parent keeps its place without its text.
            let hidden = threads
                && q.comment.status != status
                && matches!(
                    q.comment.status,
                    CommentStatus::Spam | CommentStatus::Trashed
                );
            let more = threads && truncated.contains(&q.comment.id);
            item_json(q, url, hidden, more)
        })
        .collect();
    let next = next.map_or(Out::Null, |(at, id)| Out::Str(cursor(at, id)));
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
    let report = |m: &str| log_failure(ctx.request_id.as_str(), m);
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
    if matches!(action, Moderation::Approve) {
        let what = crate::plugin_events::Saved::Comment { id: id.0 };
        crate::plugin_events::after(&ctx.env, &scope, what, ctx.now, ctx.store.calls());
    }
    Ok(Reply::empty())
}

/// `POST /api/v1/comments/{id}/reply` `{body}`: 201 with the new comment as a queue item. The
/// signed-in user's display name is its author name; no Turnstile and no per-address limiter
/// (the caller is authenticated); it answers on a closed post too.
pub async fn reply(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.user()?;
    let scope = Scope::new(ctx.request_id.clone(), Some(user.id));
    let now = u64::try_from(ctx.now).unwrap_or(0);
    let report = |m: &str| log_failure(ctx.request_id.as_str(), m);
    let actor = Actor {
        id: user.id,
        role: user.role,
    };
    let id = plumblog_store::comment::reply_as_author(
        &ctx.store,
        &scope,
        actor,
        &user.display_name,
        CommentId(input.id()),
        input.str("body").unwrap_or_default(),
        now,
        report,
    )
    .await
    .map_err(|e| {
        if e.code != ErrorCode::NotFound {
            worker::console_error!(
                "[{}] comment.reply {} failed: {e}",
                ctx.request_id.as_str(),
                input.id()
            );
        }
        e
    })?;
    // The author's reply is approved at once: a comment readers now see.
    let what = crate::plugin_events::Saved::Comment { id: id.0 };
    crate::plugin_events::after(&ctx.env, &scope, what, ctx.now, ctx.store.calls());
    let urls = crate::pages::try_post_urls(&ctx.store).await?;
    // One read for the new comment with its post, then the same item the queue returns.
    let c = ctx.store.get_comment(id).await?;
    let post = ctx.store.get_post(c.post_id).await?;
    let url = (post.status == PostStatus::Published).then(|| urls.url(&post.lang, &post.slug));
    let q = QueuedComment {
        post_lang: post.lang.clone(),
        post_slug: post.slug.clone(),
        post_title: post.title.clone(),
        post_status: post.status,
        comment: c,
    };
    Ok(Reply::json(201, item_json(&q, url, false, false)))
}

/// `GET /api/v1/comments/setup`: Turnstile's state (the first missing piece, from the real
/// settings and secret) and the limits the Worker enforces, for the read-only Comments settings.
pub async fn setup(ctx: &Ctx, _p: &Principal, _input: &Input) -> Result<Reply> {
    let key = ctx.store.get_setting(TURNSTILE_SITE_KEY).await?;
    let has_key = key.is_some_and(|v| json_string(&v).is_some_and(|k| !k.is_empty()));
    let has_secret = ctx
        .env
        .secret("TURNSTILE_SECRET")
        .is_ok_and(|s| !s.to_string().is_empty());
    let has_origin = site::configured(ctx).await.is_ok_and(|s| s.is_some());
    let state = match (has_key, has_secret, has_origin) {
        (false, _, _) => "site_key",
        (_, false, _) => "secret",
        (_, _, false) => "origin",
        _ => "ready",
    };
    let mail = match ctx.store.mail_row().await? {
        Some(r) => (
            crate::mail::state_word(&r, crate::mail::has_binding(&ctx.env)),
            r.last_sent_ms,
        ),
        None => ("off", 0),
    };
    let replies = crate::mail::replies_word(
        &ctx.store.replies_gate().await?,
        crate::mail::has_binding(&ctx.env),
    );
    Ok(Reply::json(
        200,
        object(&[
            ("turnstile", Out::Str(state.to_owned())),
            // What the admin's "Turn on the bot check" needs, and which version said all this: a
            // stored secret runs only from the next version on.
            (
                "token_stored",
                Out::Bool(crate::cf_token::remembered(&ctx.env).is_some()),
            ),
            (
                "admin_updates",
                Out::Bool(crate::api::v1::update::admin_updates_on(ctx).await?),
            ),
            (
                "version_id",
                crate::version_id(&ctx.env).map_or(Out::Null, Out::Str),
            ),
            // Only `blog deploy` says which Worker this is.
            (
                "deployed_by_cli",
                Out::Bool(
                    ["CF_ACCOUNT_ID", "CF_SCRIPT_NAME"]
                        .iter()
                        .all(|n| ctx.env.var(n).is_ok_and(|v| !v.to_string().is_empty())),
                ),
            ),
            ("mail", Out::Str(mail.0.to_owned())),
            ("mail_last_sent", Out::Int(mail.1)),
            ("replies", Out::Str(replies.to_owned())),
            ("edit_minutes", Out::Int(EDIT_WINDOW_MS / 60_000)),
            ("rate_count", Out::Int(COMMENTS_PER_WINDOW)),
            ("rate_minutes", Out::Int(COMMENTS_WINDOW_MS / 60_000)),
        ]),
    ))
}

/// `GET /api/v1/commenters/{id}`: the browser's trust state and how many of its comments wait.
pub async fn commenter(ctx: &Ctx, _p: &Principal, input: &Input) -> Result<Reply> {
    let id = CommenterId(input.id());
    let c = ctx.store.commenter(id).await?;
    let pending = ctx.store.count_pending_of(id).await?;
    Ok(Reply::json(
        200,
        object(&[
            ("id", Out::Int(c.id.0)),
            ("status", Out::Str(c.status.as_str().to_owned())),
            ("created_at", Out::Int(c.created_at)),
            ("pending", Out::Int(i64::from(pending))),
            ("bulk_max", Out::Int(i64::from(BROWSER_BULK_MAX))),
        ]),
    ))
}

/// The one place a failed audit write is logged: a single copy of the `format!` machinery
/// instead of one inlined into every moderation handler.
#[inline(never)]
fn log_failure(request_id: &str, m: &str) {
    worker::console_error!("[{request_id}] {m}");
}

/// `PUT /api/v1/commenters/{id}/status` `{status, bulk?}`: 200. Trusts, blocks or resets one
/// browser; `bulk` also moves that browser's pending comments (and no other row).
pub async fn set_commenter(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let status = CommenterStatus::parse(input.str("status").unwrap_or_default())
        .ok_or_else(|| invalid("status", "new, trusted or blocked"))?;
    let user = p.user()?;
    let scope = Scope::new(ctx.request_id.clone(), Some(user.id));
    let now = u64::try_from(ctx.now).unwrap_or(0);
    let report = |m: &str| log_failure(ctx.request_id.as_str(), m);
    let actor = Actor {
        id: user.id,
        role: user.role,
    };
    let done = set_browser_status(
        &ctx.store,
        &scope,
        Some(actor),
        CommenterId(input.id()),
        status,
        input.bool("bulk").unwrap_or(false),
        now,
        report,
    )
    .await?;
    Ok(Reply::json(
        200,
        object(&[
            ("id", Out::Int(done.commenter.id.0)),
            (
                "status",
                Out::Str(done.commenter.status.as_str().to_owned()),
            ),
            ("moved", Out::Int(i64::from(done.moved))),
            ("pending", Out::Int(i64::from(done.pending))),
            ("bulk_max", Out::Int(i64::from(BROWSER_BULK_MAX))),
        ]),
    ))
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
