//! Reader comments (`comments`): storage, and the rules every caller shares (limits,
//! when a post is open, who may moderate), so the Worker route and a future admin or API
//! cannot drift apart (docs/ARCHITECTURE.md, Reader site).

use crate::{PendingWindow, Post, PostStatus, SettingsStore};
pub use plumblog_comments::{
    Actor, BODY_MAX, COUNT_CAP, Checked, Comment, CommentCounts, CommentRefs, CommentStatus,
    Commenter, CommenterId, CommenterStatus, LINKS_MAX, Moderation, NAME_MAX, NewComment,
    NewCommenter, SETTING_ENABLED, check,
};
use plumblog_comments::{allowed, trust};
use plumblog_markdown::render_comment;
use plumblog_model::{CommentId, Permission, PostId, Result, Role};
use plumblog_syslog::{EventKind, LogSink, Scope, record};

/// A comment in the moderation queue and its post's language, slug, title and status (for
/// the public link, only when readers can open it, and context).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedComment {
    pub comment: Comment,
    pub post_lang: String,
    pub post_slug: String,
    pub post_title: String,
    pub post_status: PostStatus,
}

/// A page of the threads view: whole threads, never a piece of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadsPage {
    /// Thread by thread (the thread's first comment of the status first in the list), each
    /// thread's root first and then its replies, oldest first, at most [`THREAD_REPLIES_MAX`]
    /// replies per thread.
    pub comments: Vec<QueuedComment>,
    /// The `(created_at, id)` to pass as `after` for the next page; `None` on the last page.
    pub next: Option<(i64, CommentId)>,
    /// Roots of the threads that had more replies than were returned.
    pub truncated: Vec<CommentId>,
}

/// Replies returned per thread in the threads view; a longer thread is marked in
/// [`ThreadsPage::truncated`].
pub const THREAD_REPLIES_MAX: usize = 100;

/// The most pending comments one "trust" or "block" press moves; the rest stay pending and the
/// answer says how many.
pub const BROWSER_BULK_MAX: u32 = 500;

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait CommentStore {
    /// `InvalidInput` if the post is missing, or the parent is missing or on another post.
    /// Bumps the content version if the status is approved.
    async fn add_comment(&self, comment: NewComment) -> Result<CommentId>;
    /// `NotFound`.
    async fn get_comment(&self, id: CommentId) -> Result<Comment>;
    /// The newest `limit` (capped at [`crate::MAX_PAGE`]) comments of a post with `status`
    /// after skipping the `skip` newest ones (`skip` 0 is the post page; each older page of
    /// comments skips the pages before it), returned oldest first (`created_at`, id), and
    /// whether older ones were left out.
    async fn latest_comments(
        &self,
        post: PostId,
        status: CommentStatus,
        limit: u32,
        skip: u32,
    ) -> Result<(Vec<Comment>, bool)>;
    /// Oldest first (`created_at`, id).
    async fn list_comments(&self, post: PostId, status: CommentStatus) -> Result<Vec<Comment>>;
    /// The pending and approved comments `commenter` wrote on `post`, oldest first (`created_at`,
    /// id), at most [`OWN_MAX`]: what the reader's own browser may be shown back.
    async fn own_comments(&self, post: PostId, commenter: CommenterId) -> Result<Vec<Comment>>;
    /// Moderation queue, oldest first (`created_at`, id), each comment with what a moderator
    /// needs of its post (one query: the post is joined). `after` is the `(created_at, id)`
    /// of the last comment of the previous page; the page starts strictly after it. At most
    /// `limit` (capped at [`crate::MAX_PAGE`]) rows, and whether more follow.
    async fn list_comments_by_status(
        &self,
        status: CommentStatus,
        after: Option<(i64, CommentId)>,
        limit: u32,
    ) -> Result<(Vec<QueuedComment>, bool)>;
    /// The threads that hold a comment with `status`, whole: each thread appears once, on the
    /// page of its first comment with that status (oldest first by `(created_at, id)`, paged
    /// like [`Self::list_comments_by_status`] with `after` from [`ThreadsPage::next`]), with
    /// every comment of it in any status, so a moderator sees the conversation. At most `limit`
    /// (capped at [`crate::MAX_PAGE`]) threads.
    async fn list_threads(
        &self,
        status: CommentStatus,
        after: Option<(i64, CommentId)>,
        limit: u32,
    ) -> Result<ThreadsPage>;
    /// The pending comments with an id above `after`, lowest id first, at most `limit` (capped at
    /// [`crate::MAX_PAGE`]), each with its post, and how many comments wait in all: what an owner
    /// notice (comments phase C5) is made of. Reads only the pending rows.
    async fn pending_after(&self, after: CommentId, limit: u32) -> Result<PendingWindow>;
    /// The highest id among the pending comments (0 when none wait): where a new listener starts.
    async fn newest_pending(&self) -> Result<CommentId>;
    /// How many comments hold each status, across all posts, each counted up to
    /// [`COUNT_CAP`] (reads at most that many rows per status).
    async fn count_comments_by_status(&self) -> Result<CommentCounts>;
    /// Every comment, any status, by id ascending, strictly after `after` (the export
    /// listing; the primary key alone, so a spam flood costs only the rows of the page).
    /// At most `limit` (capped at [`crate::MAX_PAGE`]) rows, and whether more follow.
    async fn comments_by_id(
        &self,
        after: Option<CommentId>,
        limit: u32,
    ) -> Result<(Vec<Comment>, bool)>;
    /// `NotFound`. Bumps if the old or new status is approved.
    async fn set_comment_status(&self, id: CommentId, status: CommentStatus) -> Result<()>;
    /// `NotFound`. Replies (at any depth) go too; bumps if any deleted comment was approved.
    async fn delete_comment(&self, id: CommentId) -> Result<()>;
    /// `InvalidInput` if `key_hash` is taken (a hash collision of random keys, or a replay).
    async fn add_commenter(&self, commenter: NewCommenter) -> Result<Commenter>;
    /// The browser behind a key hash, if any.
    async fn commenter_by_key_hash(&self, key_hash: &str) -> Result<Option<Commenter>>;
    /// `NotFound`. A comment of a blocked browser is stored as spam by the caller; this only
    /// changes the row.
    async fn set_commenter_status(&self, id: CommenterId, status: CommenterStatus) -> Result<()>;
    /// `NotFound`.
    async fn commenter(&self, id: CommenterId) -> Result<Commenter>;
    /// How many comments of this browser are pending, counted up to `BROWSER_BULK_MAX + 1` (so
    /// "more than a bulk move takes" is visible). Reads that browser's rows only.
    async fn count_pending_of(&self, id: CommenterId) -> Result<u32>;
    /// Moves up to `limit` of this browser's PENDING comments to `to` (spam or approved), oldest
    /// first, and no other row; returns how many moved. Approving locks the edit window like
    /// `set_comment_status`; bumps the content version when it approves any.
    async fn move_pending_of(&self, id: CommenterId, to: CommentStatus, limit: u32) -> Result<u32>;
    /// Makes a `new` browser `trusted`; any other status is left alone. Not an error when the
    /// browser is already trusted or blocked, or gone.
    async fn trust_commenter_if_new(&self, id: CommenterId) -> Result<()>;
    /// `NotFound`; `comments.closed` unless the comment is pending or approved and not locked
    /// (judged in the write itself, like [`Self::edit_comment`]). Trashes it; bumps the content
    /// version if it was approved. The author's own take-down.
    async fn trash_comment_if_open(&self, id: CommentId) -> Result<()>;
    /// `NotFound`; `comments.closed` once the comment is locked, spam or trashed (judged in the
    /// write itself, so an edit read before an approval cannot land after it). Replaces the
    /// text and sets `edited_at`; the status stays. Bumps the content
    /// version if the comment is approved.
    async fn edit_comment(
        &self,
        id: CommentId,
        body: &str,
        body_html: &str,
        edited_at: i64,
    ) -> Result<()>;
}

/// Whether readers may comment on `post` now: the site switch is on, the post is published
/// and its own switch is on. No auto-close.
#[must_use]
pub fn is_open(site_enabled: bool, post: &Post) -> bool {
    plumblog_comments::is_open(
        site_enabled,
        post.status == PostStatus::Published,
        post.comments_enabled,
    )
}

/// The site switch. On by default: only JSON `false` turns it off, so a missing or odd value
/// never silently closes comments.
///
/// # Errors
/// The store read.
pub async fn site_enabled<S: SettingsStore>(store: &S) -> Result<bool> {
    Ok(store.get_setting(SETTING_ENABLED).await?.as_deref() != Some("false"))
}

/// Turns comments on or off for the whole site: a setting, so owner only.
///
/// # Errors
/// `auth.unauthenticated` without a role, `auth.forbidden` for a writer, or the store write.
pub async fn set_site_enabled<S: SettingsStore + LogSink>(
    store: &S,
    scope: &Scope,
    role: Option<Role>,
    on: bool,
    now_ms: u64,
    report: impl FnOnce(&str),
) -> Result<()> {
    allowed(role, Permission::ManageSettings)?;
    let now = i64::try_from(now_ms).unwrap_or(i64::MAX);
    store
        .put_setting(SETTING_ENABLED, if on { "true" } else { "false" }, now)
        .await?;
    let event = scope
        .event(EventKind::SettingsChanged, now_ms)
        .subject(SETTING_ENABLED)
        .field("value", if on { "true" } else { "false" });
    record(store, event, report).await;
    Ok(())
}

/// Stores a checked comment as pending and records one `comment.created` event with ids
/// only. The caller has already verified the reader (Turnstile) and the rate limit.
///
/// # Errors
/// The store write (`input.invalid` if the post vanished meanwhile).
pub async fn submit<S: CommentStore + LogSink>(
    store: &S,
    scope: &Scope,
    post: PostId,
    comment: Checked,
    now_ms: u64,
    report: impl FnOnce(&str),
) -> Result<CommentId> {
    let id = store
        .add_comment(NewComment {
            post_id: post,
            // Flat list in v1: readers cannot reply.
            parent_id: None,
            author_name: comment.name,
            // Rendered once here, so page builds never parse Markdown and a later renderer
            // change does not rewrite old comments (docs/ARCHITECTURE.md, Decision log).
            body_html: Some(render_comment(&comment.body).html),
            body: comment.body,
            status: CommentStatus::Pending,
            created_at: i64::try_from(now_ms).unwrap_or(i64::MAX),
            links: CommentRefs::default(),
        })
        .await?;
    let event = scope
        .event(EventKind::CommentCreated, now_ms)
        .field("post", &post.0.to_string())
        .field("comment", &id.0.to_string());
    record(store, event, report).await;
    Ok(id)
}

/// What a browser's post became: the comment and the status it was stored with (`approved` for
/// a trusted browser, `pending` for a new one, `spam` for a blocked one; the reader is told
/// "awaiting moderation" for the last two alike, so a spammer is not tipped off).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Posted {
    pub id: CommentId,
    pub status: CommentStatus,
}

/// Stores a checked comment for the browser behind `key_hash` (SHA-256 hex of its cookie key):
/// a browser never seen is added as `new`, and the comment's status follows the browser's
/// ([`plumblog_comments::trust::status_for`]). `reply_to` answers an approved comment of the
/// same post, one level deep. Records one `comment.created` event, ids only. The caller has
/// already verified the reader (Turnstile) and the rate limit.
///
/// # Errors
/// `comments.form_invalid` when `reply_to` is missing, on another post or not approved; the
/// store write (`input.invalid` if the post vanished meanwhile).
#[allow(clippy::too_many_arguments)]
pub async fn submit_as<S: CommentStore + LogSink>(
    store: &S,
    scope: &Scope,
    post: PostId,
    comment: Checked,
    key_hash: &str,
    reply_to: Option<CommentId>,
    now_ms: u64,
    report: impl FnOnce(&str),
) -> Result<Posted> {
    let now = i64::try_from(now_ms).unwrap_or(i64::MAX);
    // The reply target is judged first: a refused post must leave no commenter row behind.
    let (parent_id, mut links) = match reply_to {
        None => (None, CommentRefs::default()),
        Some(target) => {
            let bad =
                |d: &str| plumblog_model::Error::new(plumblog_model::ErrorCode::CommentForm, d);
            let target = store
                .get_comment(target)
                .await
                .map_err(|_| bad("reply target"))?;
            let root = match target.parent_id {
                Some(id) => Some(store.get_comment(id).await.map_err(|_| bad("reply root"))?),
                None => None,
            };
            let (root_id, links) = trust::reply_links(&target, root.as_ref(), post)
                .map_err(|_| bad("reply target"))?;
            (Some(root_id), links)
        }
    };
    let browser = if let Some(b) = store.commenter_by_key_hash(key_hash).await? {
        b
    } else {
        let new = NewCommenter {
            key_hash: key_hash.to_owned(),
            name: comment.name.clone(),
            created_at: now,
        };
        match store.add_commenter(new).await {
            Ok(b) => b,
            // Two posts of one new browser at once: the other won the insert.
            Err(e) => match store.commenter_by_key_hash(key_hash).await? {
                Some(b) => b,
                None => return Err(e),
            },
        }
    };
    links.commenter_id = Some(browser.id);
    let status = trust::status_for(Some(browser.status));
    let id = store
        .add_comment(NewComment {
            post_id: post,
            parent_id,
            author_name: comment.name,
            // Rendered once here, so page builds never parse Markdown and a later renderer
            // change does not rewrite old comments (docs/ARCHITECTURE.md, Decision log).
            body_html: Some(render_comment(&comment.body).html),
            body: comment.body,
            status,
            created_at: now,
            links,
        })
        .await?;
    let event = scope
        .event(EventKind::CommentCreated, now_ms)
        .field("post", &post.0.to_string())
        .field("comment", &id.0.to_string());
    record(store, event, report).await;
    Ok(Posted { id, status })
}

/// The owner's or a writer's reply to an approved comment, from the admin: stored approved as
/// `author` (the "Author" badge), under the thread root, answering `target`. It follows no
/// reader rule about the post being open (an owner may answer on a closed post) and no edit
/// window (it has no browser behind it). Records one `comment.created` event, ids only.
///
/// # Errors
/// `auth.forbidden` without `comment.moderate`, `store.not_found` for an unknown target,
/// `comments.form_invalid` when the target or its root is not approved, `comments.body_invalid`
/// and `comments.too_many_links` from the shared check; the store write.
#[allow(clippy::too_many_arguments)]
pub async fn reply_as_author<S: CommentStore + LogSink>(
    store: &S,
    scope: &Scope,
    actor: Actor,
    author_name: &str,
    target: CommentId,
    body: &str,
    now_ms: u64,
    report: impl FnOnce(&str),
) -> Result<CommentId> {
    allowed(Some(actor.role), Permission::ModerateComments)?;
    let target = store.get_comment(target).await?;
    let root = match target.parent_id {
        Some(id) => Some(store.get_comment(id).await?),
        None => None,
    };
    let bad = |d: &str| plumblog_model::Error::new(plumblog_model::ErrorCode::CommentForm, d);
    let (root_id, mut links) = trust::reply_links(&target, root.as_ref(), target.post_id)
        .map_err(|_| bad("reply target"))?;
    links.author_user_id = Some(actor.id);
    let checked = check(author_name, body)?;
    let id = store
        .add_comment(NewComment {
            post_id: target.post_id,
            parent_id: Some(root_id),
            author_name: checked.name,
            body_html: Some(render_comment(&checked.body).html),
            body: checked.body,
            status: CommentStatus::Approved,
            created_at: i64::try_from(now_ms).unwrap_or(i64::MAX),
            links,
        })
        .await?;
    let event = scope
        .event(EventKind::CommentCreated, now_ms)
        .actor(Some(actor.id))
        .field("post", &target.post_id.0.to_string())
        .field("comment", &id.0.to_string());
    record(store, event, report).await;
    Ok(id)
}

/// The comment `id` if the browser behind `key_hash` wrote it, is not blocked, and is inside the
/// edit window; `auth.forbidden` for anyone else (an unknown key and another browser's comment
/// look the same), `comments.closed` once the window is over.
async fn own_comment<S: CommentStore>(
    store: &S,
    key_hash: &str,
    post: PostId,
    id: CommentId,
    now_ms: u64,
) -> Result<Comment> {
    let forbidden =
        || plumblog_model::Error::new(plumblog_model::ErrorCode::Forbidden, "not yours");
    let browser = store
        .commenter_by_key_hash(key_hash)
        .await?
        .ok_or_else(forbidden)?;
    let comment = store.get_comment(id).await.map_err(|_| forbidden())?;
    // A spam or trashed comment is the moderator's decision: the author cannot touch it.
    let live = matches!(
        comment.status,
        CommentStatus::Pending | CommentStatus::Approved
    );
    // `post` is the one the form was sent to (the caller has checked it is open): a comment is
    // never changed through another post's URL.
    if browser.status == CommenterStatus::Blocked
        || !live
        || comment.post_id != post
        || !trust::is_author(&comment, browser.id)
    {
        return Err(forbidden());
    }
    let now = i64::try_from(now_ms).unwrap_or(i64::MAX);
    if comment.edit_locked || !trust::may_edit(comment.created_at, now) {
        return Err(plumblog_model::Error::new(
            plumblog_model::ErrorCode::CommentsClosed,
            "edit window over",
        ));
    }
    Ok(comment)
}

/// The sanitized HTML a comment with this body would be stored with: the same limits and the
/// same renderer as [`submit_as`], so a preview shows what will be posted. Stores nothing.
///
/// # Errors
/// `comments.body_invalid` (empty or over the limit) and `comments.too_many_links`.
pub fn preview_html(body: &str) -> Result<String> {
    // The name is not part of a preview; any valid one passes the shared check.
    let checked = check("preview", body)?;
    Ok(render_comment(&checked.body).html)
}

/// The most own comments one browser gets back for one post.
pub const OWN_MAX: u32 = 50;

/// Whether the browser behind `key_hash` wrote comment `id` and is not blocked: two reads, no
/// write. The Worker asks it before the limiter, so a junk key or another browser's comment is
/// refused without a limiter row (the limiter counts only real attempts).
///
/// # Errors
/// The store reads.
pub async fn is_own<S: CommentStore>(store: &S, key_hash: &str, id: CommentId) -> Result<bool> {
    let Some(browser) = store.commenter_by_key_hash(key_hash).await? else {
        return Ok(false);
    };
    if browser.status == CommenterStatus::Blocked {
        return Ok(false);
    }
    Ok(store
        .get_comment(id)
        .await
        .is_ok_and(|c| trust::is_author(&c, browser.id)))
}

/// The browser's own live comments on `post`, or `None` for an unknown or blocked browser
/// (the Worker answers both with the same empty 204, so a blocked browser is not tipped off).
///
/// # Errors
/// The store reads.
pub async fn own_on_post<S: CommentStore>(
    store: &S,
    key_hash: &str,
    post: PostId,
) -> Result<Option<Vec<Comment>>> {
    let Some(browser) = store.commenter_by_key_hash(key_hash).await? else {
        return Ok(None);
    };
    if browser.status == CommenterStatus::Blocked {
        return Ok(None);
    }
    store.own_comments(post, browser.id).await.map(Some)
}

/// Replaces the text of the author's own comment within [`trust::EDIT_WINDOW_MS`] of posting.
/// The status stays (an approved comment stays approved), `edited_at` is set.
///
/// # Errors
/// See [`own_comment`]; the text limits of [`check`]; the store write.
pub async fn edit_own<S: CommentStore>(
    store: &S,
    key_hash: &str,
    post: PostId,
    id: CommentId,
    body: &str,
    now_ms: u64,
) -> Result<()> {
    let comment = own_comment(store, key_hash, post, id, now_ms).await?;
    let checked = check(&comment.author_name, body)?;
    let now = i64::try_from(now_ms).unwrap_or(i64::MAX);
    let html = render_comment(&checked.body).html;
    store.edit_comment(id, &checked.body, &html, now).await
}

/// Takes the author's own comment down within the edit window: a soft trash (the moderator can
/// still see and restore it), never a delete, so replies to it stay.
///
/// # Errors
/// See [`own_comment`]; the store write.
pub async fn delete_own<S: CommentStore>(
    store: &S,
    key_hash: &str,
    post: PostId,
    id: CommentId,
    now_ms: u64,
) -> Result<()> {
    own_comment(store, key_hash, post, id, now_ms).await?;
    // Guarded in the write: a moderator may approve between the read above and this.
    store.trash_comment_if_open(id).await
}

/// What `set_browser_status` did: the browser as it is now, how many pending comments moved with
/// it, and how many are still pending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserChange {
    pub commenter: Commenter,
    pub moved: u32,
    pub pending: u32,
}

/// Trusts, blocks or resets one browser (`commenter`), and with `bulk` also moves its pending
/// comments: blocked sends them to spam, trusted approves them (`new` has nothing to move, so
/// `bulk` is refused there). Only that browser's pending rows are touched, at most
/// `BROWSER_BULK_MAX` per call. Records one `commenter.moderated` event with ids, the old and new state and a count.
///
/// # Errors
/// `auth.forbidden` without the permission, `input.invalid` for `bulk` on a reset, `store.not_found`
/// for an unknown browser, or a store failure.
#[allow(clippy::too_many_arguments)]
pub async fn set_browser_status<S: CommentStore + LogSink>(
    store: &S,
    scope: &Scope,
    actor: Option<Actor>,
    id: CommenterId,
    status: CommenterStatus,
    bulk: bool,
    now_ms: u64,
    report: impl FnOnce(&str),
) -> Result<BrowserChange> {
    allowed(actor.map(|a| a.role), Permission::ModerateComments)?;
    let to = match (bulk, status) {
        (false, _) => None,
        (true, CommenterStatus::Blocked) => Some(CommentStatus::Spam),
        (true, CommenterStatus::Trusted) => Some(CommentStatus::Approved),
        (true, CommenterStatus::New) => {
            return Err(plumblog_model::Error::new(
                plumblog_model::ErrorCode::InvalidInput,
                "a reset has no pending comments to move",
            ));
        }
    };
    let before = store.commenter(id).await?;
    let old = before.status;
    store.set_commenter_status(id, status).await?;
    let moved = match to {
        Some(to) => store.move_pending_of(id, to, BROWSER_BULK_MAX).await?,
        None => 0,
    };
    let pending = store.count_pending_of(id).await?;
    let event = scope
        .event(EventKind::CommenterModerated, now_ms)
        .actor(actor.map(|a| a.id))
        .field("commenter", &id.0.to_string())
        .field("old", old.as_str())
        .field("status", status.as_str())
        .field("moved", &moved.to_string());
    record(store, event, report).await;
    Ok(BrowserChange {
        commenter: Commenter { status, ..before },
        moved,
        pending,
    })
}

/// Approves, spams, trashes or deletes a comment, then records one `comment.moderated`
/// event (comment id, post id, new status; the actor is the scope's user). Never the
/// comment's name or text. The store bumps the content version when readers see a change.
///
/// # Errors
/// `auth.unauthenticated` without an actor, `auth.forbidden` without `comment.moderate`,
/// `store.not_found` for an unknown comment, or the store write.
pub async fn moderate<S: CommentStore + LogSink>(
    store: &S,
    scope: &Scope,
    actor: Option<Actor>,
    id: CommentId,
    action: Moderation,
    now_ms: u64,
    report: impl FnOnce(&str),
) -> Result<()> {
    allowed(actor.map(|a| a.role), Permission::ModerateComments)?;
    let comment = store.get_comment(id).await?;
    let status = action.target();
    match status {
        Some(status) => store.set_comment_status(id, status).await?,
        None => store.delete_comment(id).await?,
    }
    // Approving a first comment is the owner vouching for that browser.
    if action == Moderation::Approve
        && let Some(commenter) = comment.links.commenter_id
    {
        store.trust_commenter_if_new(commenter).await?;
    }
    log_moderation(store, scope, actor, &comment, action, now_ms, report).await;
    Ok(())
}

async fn log_moderation<S: LogSink>(
    store: &S,
    scope: &Scope,
    actor: Option<Actor>,
    comment: &Comment,
    action: Moderation,
    now_ms: u64,
    report: impl FnOnce(&str),
) {
    let event = scope
        .event(EventKind::CommentModerated, now_ms)
        .actor(actor.map(|a| a.id))
        .field("comment", &comment.id.0.to_string())
        .field("post", &comment.post_id.0.to_string())
        .field("status", action.as_str());
    record(store, event, report).await;
}

#[cfg(test)]
mod tests {
    use super::{Actor, BODY_MAX, LINKS_MAX, Moderation, NAME_MAX, check, moderate};
    use super::{set_site_enabled, site_enabled};
    use crate::memory::MemoryStore;
    use plumblog_model::{CommentId, ErrorCode};
    use plumblog_model::{RequestId, Role, UserId};
    use plumblog_syslog::Scope;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    fn run<F: Future>(f: F) -> F::Output {
        match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("memory store future was pending"),
        }
    }

    fn code<T: std::fmt::Debug>(r: plumblog_model::Result<T>) -> ErrorCode {
        r.expect_err("must be refused").code
    }

    #[test]
    fn limits() {
        let ok = check("  Ann  ", " hi ").unwrap();
        assert_eq!((ok.name.as_str(), ok.body.as_str()), ("Ann", "hi"));
        assert_eq!(
            check(&"n".repeat(NAME_MAX), "b").unwrap().name.len(),
            NAME_MAX
        );
        assert_eq!(
            code(check(&"n".repeat(NAME_MAX + 1), "b")),
            ErrorCode::CommentName
        );
        assert_eq!(code(check("   ", "b")), ErrorCode::CommentName);
        // Invisible characters alone are no name, and never reach a stored name.
        assert_eq!(
            code(check("\u{200b}\u{202e}\u{2066}", "b")),
            ErrorCode::CommentName
        );
        assert_eq!(check("A\u{202e}nn\u{200b}", "b").unwrap().name, "Ann");
        // Characters that show as nothing (Hangul fillers, Arabic letter mark, Mongolian vowel
        // separator, grapheme joiner, variation selectors, braille blank) cannot make a blank
        // name, and a tag character cannot hide inside one.
        for blank in [
            "\u{3164}",
            "\u{115f}",
            "\u{61c}",
            "\u{180e}",
            "\u{34f}",
            "\u{fe00}\u{fe0f}",
            "\u{2800}",
            "\u{e0041}",
        ] {
            assert_eq!(code(check(blank, "b")), ErrorCode::CommentName, "{blank:?}");
        }
        assert_eq!(check("Ann\u{e0041}", "b").unwrap().name, "Ann");
        assert_eq!(
            check("A\u{61c}n\u{fe0f}n\u{3164}", "b").unwrap().name,
            "Ann"
        );
        // Vietnamese marks are combining characters too (NFD), and stay.
        assert_eq!(check("Ha\u{300}", "b").unwrap().name, "Ha\u{300}");
        assert_eq!(code(check("Ann", " \n ")), ErrorCode::CommentBody);
        assert!(check("Ann", &"\u{1ea1}".repeat(BODY_MAX)).is_ok());
        assert_eq!(
            code(check("Ann", &"b".repeat(BODY_MAX + 1))),
            ErrorCode::CommentBody
        );
        let links = |n: usize| "https://a.example/ ".repeat(n);
        assert!(check("Ann", &links(LINKS_MAX)).is_ok());
        assert_eq!(
            code(check("Ann", &links(LINKS_MAX + 1))),
            ErrorCode::CommentLinks
        );
        // Refused links count too: they are spam all the same.
        let bad = "[x](javascript:a) ".repeat(LINKS_MAX + 1);
        assert_eq!(code(check("Ann", &bad)), ErrorCode::CommentLinks);
        // CRLF and lone CR count as one break and are stored as LF.
        let crlf = format!("{}\r\n{}\rx", "a".repeat(BODY_MAX - 4), "b");
        assert_eq!(
            crlf.chars().count(),
            BODY_MAX + 1,
            "over the limit before normalising"
        );
        let stored = check("Ann", &crlf).unwrap().body;
        assert!(!stored.contains('\r'));
        assert_eq!(stored.chars().count(), BODY_MAX);
        // The stored body is the reader's Markdown, not HTML.
        assert_eq!(
            check("Ann", "<script>x</script>").unwrap().body,
            "<script>x</script>"
        );
    }

    #[test]
    fn an_author_reply_needs_a_real_target() {
        let db = MemoryStore::default();
        let scope = Scope::new(RequestId::unknown(), None);
        let reply = |role, target| {
            run(super::reply_as_author(
                &db,
                &scope,
                Actor {
                    id: UserId(1),
                    role,
                },
                "Plum",
                CommentId(target),
                "hello",
                1,
                |_| {},
            ))
        };
        // Both roles may moderate (a read token never reaches this); an unknown target is not found.
        assert_eq!(code(reply(Role::Writer, 1)), ErrorCode::NotFound);
        assert_eq!(code(reply(Role::Owner, 1)), ErrorCode::NotFound);
    }

    #[test]
    fn an_empty_store_has_no_threads() {
        use super::CommentStore;
        let db = MemoryStore::default();
        let page = run(db.list_threads(super::CommentStatus::Pending, None, 10)).unwrap();
        assert!(page.comments.is_empty() && page.next.is_none() && page.truncated.is_empty());
    }

    #[test]
    fn moderation_needs_the_permission() {
        let db = MemoryStore::default();
        let scope = Scope::new(RequestId::unknown(), None);
        let actor = |role| {
            Some(Actor {
                id: UserId(1),
                role,
            })
        };
        // Permission is checked before the store is read: unknown ids still say who may not.
        let none = run(moderate(
            &db,
            &scope,
            None,
            CommentId(1),
            Moderation::Approve,
            1,
            |_| {},
        ));
        assert_eq!(code(none), ErrorCode::Unauthenticated);
        for role in [Role::Owner, Role::Writer] {
            let r = run(moderate(
                &db,
                &scope,
                actor(role),
                CommentId(1),
                Moderation::Spam,
                1,
                |_| {},
            ));
            assert_eq!(
                code(r),
                ErrorCode::NotFound,
                "{role:?} passes the permission check"
            );
        }
    }

    #[test]
    fn site_switch_is_owner_only_and_on_by_default() {
        let db = MemoryStore::default();
        let scope = Scope::new(RequestId::unknown(), None);
        assert!(run(site_enabled(&db)).unwrap());
        let set = |role, on| run(set_site_enabled(&db, &scope, role, on, 1, |_| {}));
        assert_eq!(code(set(Some(Role::Writer), false)), ErrorCode::Forbidden);
        assert_eq!(code(set(None, false)), ErrorCode::Unauthenticated);
        assert!(run(site_enabled(&db)).unwrap());
        set(Some(Role::Owner), false).unwrap();
        assert!(!run(site_enabled(&db)).unwrap());
        set(Some(Role::Owner), true).unwrap();
        assert!(run(site_enabled(&db)).unwrap());
    }
}
