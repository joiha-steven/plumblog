//! What a comment is: the row types and counts every layer shares.

use plumblog_model::{CommentId, PostId, UserId, stable_codes};

stable_codes! {
    /// Stored in `comments.status`.
    pub enum CommentStatus {
        Pending => "pending",
        Approved => "approved",
        Spam => "spam",
        Trashed => "trashed",
    }
}

/// A browser that has commented (`commenters.id`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommenterId(pub i64);

stable_codes! {
    /// Stored in `commenters.status`: `new` waits for moderation until one comment is
    /// approved, `trusted` posts at once, `blocked` is stored as spam.
    pub enum CommenterStatus {
        New => "new",
        Trusted => "trusted",
        Blocked => "blocked",
    }
}

/// A row of `commenters`: a browser, known by the hash of the key in its cookie.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commenter {
    pub id: CommenterId,
    /// Hex SHA-256 of the cookie value; the key itself is never stored.
    pub key_hash: String,
    pub name: String,
    pub status: CommenterStatus,
    pub created_at: i64,
}

/// Who and what a comment is tied to; all `None` for a plain reader comment of the old kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommentRefs {
    /// The browser that wrote it.
    pub commenter_id: Option<CommenterId>,
    /// Set for a reply by the owner or a writer (the "Author" badge).
    pub author_user_id: Option<UserId>,
    /// The comment answered. `parent_id` is the thread root; for a reply to a reply this is
    /// the reply and `parent_id` its root.
    pub reply_to_id: Option<CommentId>,
}

/// A row of `comments`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub id: CommentId,
    pub post_id: PostId,
    pub parent_id: Option<CommentId>,
    pub author_name: String,
    pub body: String,
    /// `render_comment(body)` as of the submit; `None` for rows from before
    /// `0004_comment_html.sql` (render them when the page is built).
    pub body_html: Option<String>,
    pub status: CommentStatus,
    pub created_at: i64,
    pub links: CommentRefs,
    /// Unix ms of the last edit by its author; `None` if never edited.
    pub edited_at: Option<i64>,
    /// Set when a moderator approved the comment from any other status: the author can no
    /// longer edit or take it back (approval made their browser trusted).
    pub edit_locked: bool,
}

/// Most comments counted per status: a count equal to this means "this many or more". A spam
/// flood must not make the admin's 30-second poll read every row (D1 bills rows read).
pub const COUNT_CAP: i64 = 1000;

/// How many comments hold each status; a status with none is 0. Each is at most
/// [`COUNT_CAP`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommentCounts {
    pub pending: i64,
    pub approved: i64,
    pub spam: i64,
    pub trashed: i64,
}

impl CommentCounts {
    /// Adds `n` comments of `status`, stopping at [`COUNT_CAP`].
    pub fn add(&mut self, status: CommentStatus, n: i64) {
        let slot = match status {
            CommentStatus::Pending => &mut self.pending,
            CommentStatus::Approved => &mut self.approved,
            CommentStatus::Spam => &mut self.spam,
            CommentStatus::Trashed => &mut self.trashed,
        };
        *slot = slot.saturating_add(n).min(COUNT_CAP);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewComment {
    pub post_id: PostId,
    /// Must be a comment of the same post.
    pub parent_id: Option<CommentId>,
    pub author_name: String,
    pub body: String,
    pub body_html: Option<String>,
    pub status: CommentStatus,
    pub created_at: i64,
    pub links: CommentRefs,
}

/// A new browser; the key itself is never passed on, only its hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCommenter {
    pub key_hash: String,
    pub name: String,
    pub created_at: i64,
}
