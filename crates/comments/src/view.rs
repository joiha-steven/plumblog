//! The view model a post page hands to the theme (docs/ARCHITECTURE.md, Themes: Comments).
//! The Worker reads rows and settings; this builds the data, so the page builds none itself.

use crate::{BODY_MAX, Comment, LINKS_MAX, NAME_MAX};
use plumblog_markdown::render_comment;

/// Approved comments a post page lists (the newest; paging comes later). Bounds the page's
/// size and the read.
pub const COMMENTS_SHOWN: u32 = 100;

/// The comment section of a post page (docs/ARCHITECTURE.md, Themes: Comments).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comments {
    /// Readers may send a comment now; closed posts still list approved ones.
    pub open: bool,
    /// Approved comments, oldest first.
    pub items: Vec<CommentItem>,
    /// Where the form posts.
    pub action_url: String,
    /// Turnstile site key; empty until the site configures one.
    pub turnstile_key: String,
    /// Longest comment, in characters.
    pub max_length: usize,
    /// Longest display name, in characters.
    pub name_max_length: usize,
    /// Most links in one comment.
    pub max_links: usize,
    /// Older approved comments exist beyond `items` (the page shows only the newest).
    pub more: bool,
}

/// One approved comment. `html` comes from `plumblog_markdown::render_comment`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentItem {
    pub id: i64,
    pub author: String,
    /// Written by the post's author (badge). Always false until authors can comment.
    pub owner: bool,
    /// Unix seconds, UTC.
    pub created_at: i64,
    pub html: String,
}

/// What the page read, for [`view`].
pub struct ViewInput {
    /// The site switch and the post's own switch are both on.
    pub switched_on: bool,
    /// The Turnstile site key when it and the origin are set, else empty.
    pub turnstile_key: String,
    /// Where the form posts.
    pub action_url: String,
    /// The newest approved comments, oldest first.
    pub rows: Vec<Comment>,
    /// Older approved comments exist beyond `rows`.
    pub more: bool,
}

/// The comment section, or `None` when it is closed with nothing approved: no section at
/// all, so an empty "Comments" heading never reads as an open thread (#448).
#[must_use]
pub fn view(input: ViewInput) -> Option<Comments> {
    if !input.switched_on && input.rows.is_empty() {
        return None;
    }
    let open = !input.turnstile_key.is_empty();
    let items = input
        .rows
        .into_iter()
        .map(|c| CommentItem {
            id: c.id.0,
            // Rows from before 0004_comment_html.sql have no stored HTML.
            html: c.body_html.unwrap_or_else(|| render_comment(&c.body).html),
            author: c.author_name,
            owner: false,
            // The store keeps milliseconds; dates are formatted from seconds.
            created_at: c.created_at.div_euclid(1000),
        })
        .collect();
    Some(Comments {
        open,
        items,
        action_url: input.action_url,
        turnstile_key: input.turnstile_key,
        max_length: BODY_MAX,
        name_max_length: NAME_MAX,
        max_links: LINKS_MAX,
        more: input.more,
    })
}
