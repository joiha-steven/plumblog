//! Trusted browsers (docs/decisions/2026-12-09-comments-module.md): the cookie, the status a new
//! comment gets, the edit window and the thread rules. Pure: the Worker supplies random bytes,
//! the hash and the clock.

use crate::{Comment, CommentId, CommentRefs, CommentStatus, CommenterStatus};

/// The cookie: `__Host-` makes the browser refuse it unless it is `Secure`, has `Path=/` and no
/// `Domain`, so a sibling subdomain cannot set it.
pub const COOKIE_NAME: &str = "__Host-pb_commenter";
/// Browsers cap a cookie's life at 400 days.
pub const COOKIE_MAX_AGE_S: u32 = 400 * 24 * 60 * 60;
/// How long an author may edit or delete a comment, from `created_at` (never `edited_at`).
pub const EDIT_WINDOW_MS: i64 = 15 * 60 * 1000;
/// Hex characters of a key: 32 random bytes.
const KEY_LEN: usize = 64;

/// The key as the cookie value: lowercase hex of 32 random bytes.
#[must_use]
pub fn key_hex(bytes: &[u8; 32]) -> String {
    hex(bytes)
}

/// Lowercase hex of `bytes` (the key, or its SHA-256 for `commenters.key_hash`).
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// The key in a `Cookie` request header, or `None` for none or anything that is not exactly a
/// key (so garbage costs no D1 read).
#[must_use]
pub fn key_from_cookie_header(header: &str) -> Option<&str> {
    header
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE_NAME)
        .map(|(_, v)| v)
        .filter(|v| v.len() == KEY_LEN && v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// `Set-Cookie` value that gives the browser its key.
#[must_use]
pub fn set_cookie(key: &str) -> String {
    format!(
        "{COOKIE_NAME}={key}; Max-Age={COOKIE_MAX_AGE_S}; Path=/; Secure; HttpOnly; SameSite=Lax"
    )
}

/// `Set-Cookie` value that removes the key ("forget this browser").
#[must_use]
pub fn clear_cookie() -> String {
    format!("{COOKIE_NAME}=; Max-Age=0; Path=/; Secure; HttpOnly; SameSite=Lax")
}

/// The name of the flag cookie: readable by the page's script (no `HttpOnly`), holds no key, only
/// "this browser has commented", so the script asks for its own comments only then and a reader
/// who never commented costs no request.
pub const FLAG_NAME: &str = "__Host-pb_has";

/// `Set-Cookie` value for the flag next to the key.
#[must_use]
pub fn flag_cookie() -> String {
    format!("{FLAG_NAME}=1; Max-Age={COOKIE_MAX_AGE_S}; Path=/; Secure; SameSite=Lax")
}

/// `Set-Cookie` value that removes the flag.
#[must_use]
pub fn clear_flag_cookie() -> String {
    format!("{FLAG_NAME}=; Max-Age=0; Path=/; Secure; SameSite=Lax")
}

/// The status a new comment is stored with. A browser never seen is `new`: it waits. A blocked
/// browser gets `spam`; the caller answers it exactly like a pending one, so a spammer is not
/// tipped off.
#[must_use]
pub fn status_for(commenter: Option<CommenterStatus>) -> CommentStatus {
    match commenter {
        Some(CommenterStatus::Trusted) => CommentStatus::Approved,
        Some(CommenterStatus::Blocked) => CommentStatus::Spam,
        Some(CommenterStatus::New) | None => CommentStatus::Pending,
    }
}

/// Whether the author may still edit or delete: within [`EDIT_WINDOW_MS`] of the first post.
#[must_use]
pub fn may_edit(created_at: i64, now: i64) -> bool {
    now >= created_at && now - created_at <= EDIT_WINDOW_MS
}

/// Whether `key_hash` is the key of the browser that wrote `comment`.
#[must_use]
pub fn is_author(comment: &Comment, commenter: crate::CommenterId) -> bool {
    comment.links.commenter_id == Some(commenter)
}

/// Why a reply was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyError {
    /// The comment answered is not on this post, or is not shown (only approved ones can be
    /// answered).
    NotAnswerable,
}

/// The links of a reply to `target`, one level deep: the root is `target`'s own root (or
/// `target` when it is one), `reply_to_id` is `target`. `post` is the post being commented on.
/// `root` is the thread root when `target` is itself a reply (the caller loads it): a reply
/// under a root that is trashed, spam or still waiting would hang in a thread nobody sees.
///
/// # Errors
/// [`ReplyError::NotAnswerable`] when `target` or its root is on another post or not approved,
/// or when `target` is a reply and its root was not given.
pub fn reply_links(
    target: &Comment,
    root: Option<&Comment>,
    post: plumblog_model::PostId,
) -> Result<(CommentId, CommentRefs), ReplyError> {
    let shown = |c: &Comment| c.post_id == post && c.status == CommentStatus::Approved;
    if !shown(target) {
        return Err(ReplyError::NotAnswerable);
    }
    let root_id = match (target.parent_id, root) {
        (None, _) => target.id,
        (Some(id), Some(r)) if r.id == id && shown(r) => id,
        _ => return Err(ReplyError::NotAnswerable),
    };
    Ok((
        root_id,
        CommentRefs {
            reply_to_id: Some(target.id),
            ..CommentRefs::default()
        },
    ))
}
