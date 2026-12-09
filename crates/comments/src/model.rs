//! What a comment is: the row types and counts every layer shares.

use plumblog_model::{CommentId, PostId, stable_codes};

stable_codes! {
    /// Stored in `comments.status`.
    pub enum CommentStatus {
        Pending => "pending",
        Approved => "approved",
        Spam => "spam",
        Trashed => "trashed",
    }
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
}
