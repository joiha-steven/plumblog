//! Reader comments, the rules and the shapes, with no I/O (docs/ARCHITECTURE.md, Comments).
//!
//! Nothing else in core knows the comment rules: the store keeps rows ([`model`]), the Worker
//! reads and writes them and builds pages from [`view`]. Allowed places are listed in
//! `scripts/check-comments-boundary`.

mod excerpt;
mod gate;
mod model;
mod rules;
pub mod sql;
pub mod trust;
mod view;

pub use excerpt::{EXCERPT_MAX, excerpt};
pub use gate::{
    CHECKS_PER_WINDOW, CHECKS_WINDOW_MS, COMMENTS_PER_WINDOW, COMMENTS_WINDOW_MS, CheckCounts,
    MAX_TOKEN_LEN, MINE_PER_WINDOW, PREVIEWS_PER_WINDOW, token_well_shaped,
};
pub use model::{
    COUNT_CAP, Comment, CommentCounts, CommentRefs, CommentStatus, Commenter, CommenterId,
    CommenterStatus, NewComment, NewCommenter,
};
pub use plumblog_model::CommentId;
pub use rules::{
    Actor, BODY_MAX, Checked, LINKS_MAX, Moderation, NAME_MAX, SETTING_ENABLED, allowed, check,
    is_open,
};
pub use view::{COMMENTS_SHOWN, CommentItem, Comments, ViewInput, view};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod gate_tests;

#[cfg(test)]
mod trust_tests;

#[cfg(test)]
mod view_tests;
