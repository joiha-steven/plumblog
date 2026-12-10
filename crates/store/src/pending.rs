//! What the owner notice reads (comments phase C5): the pending comments a webhook has not been
//! told about yet. Its own file so `comments.rs` stays under the length cap.

use crate::QueuedComment;

/// The pending comments after a cursor, and how many wait in all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingWindow {
    /// Oldest id first, each with its post.
    pub items: Vec<QueuedComment>,
    /// Every pending comment, counted up to [`crate::COUNT_CAP`]; 0 when `items` is empty
    /// (nothing is announced then, so it is not read).
    pub waiting: u32,
}
