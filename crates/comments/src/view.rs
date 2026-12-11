//! The view model a post page hands to the theme (docs/ARCHITECTURE.md, Themes: Comments).
//! The Worker reads rows and settings; this builds the data, so the page builds none itself.

use crate::{BODY_MAX, Comment, LINKS_MAX, NAME_MAX};
use plumblog_markdown::render_comment;
use std::collections::HashMap;

/// Approved comments one page of a post's comments lists (the newest on the post's page, the
/// ones before them on `/<post>/comments/N`). Bounds the page's size and the read.
pub const COMMENTS_SHOWN: u32 = 100;

/// The comment section of a post page (docs/ARCHITECTURE.md, Themes: Comments).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comments {
    /// Readers may send a comment now; closed posts still list approved ones.
    pub open: bool,
    /// Approved threads, oldest first: each root with its replies (one level) under it.
    pub items: Vec<CommentItem>,
    /// Every comment shown, replies included.
    pub count: usize,
    /// Where the form posts.
    pub action_url: String,
    /// Turnstile site key; empty until the site configures one.
    pub turnstile_key: String,
    /// The form offers "Email me about replies" (an open form on a site whose owner turned
    /// reply subscriptions on; docs/architecture/mail.md).
    pub subscribe: bool,
    /// Longest comment, in characters.
    pub max_length: usize,
    /// Longest display name, in characters.
    pub name_max_length: usize,
    /// Most links in one comment.
    pub max_links: usize,
    /// Older approved comments exist beyond `items` (this page of comments shows
    /// [`COMMENTS_SHOWN`] of them).
    pub more: bool,
    /// Which page of comments this is: 1 is the post's own page (the newest), 2 the
    /// [`COMMENTS_SHOWN`] before them, and so on.
    pub page: usize,
    /// The page of older comments (empty: none). The page builds the URL, as it does `action_url`.
    pub older_url: String,
    /// The page of newer comments (empty on page 1).
    pub newer_url: String,
}

/// One approved comment. `html` comes from `plumblog_markdown::render_comment`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentItem {
    pub id: i64,
    pub author: String,
    /// Written by the owner or a writer (the "Author" badge).
    pub owner: bool,
    /// Unix seconds, UTC.
    pub created_at: i64,
    pub html: String,
    /// Its author changed the text after posting.
    pub edited: bool,
    /// For a reply to another reply: that reply's author (the `@name`). Empty for a root, a
    /// reply straight to the root, and a reply whose target is not on the page.
    pub reply_to: String,
    /// The replies under a root, oldest first; always empty on a reply.
    pub replies: Vec<CommentItem>,
}

/// What the page read, for [`view`].
pub struct ViewInput {
    /// The site switch and the post's own switch are both on.
    pub switched_on: bool,
    /// The Turnstile site key when it and the origin are set, else empty.
    pub turnstile_key: String,
    /// Reply subscriptions are open on this site (settings only, so cached pages follow them).
    pub subscribe: bool,
    /// Where the form posts.
    pub action_url: String,
    /// The newest approved comments, oldest first.
    pub rows: Vec<Comment>,
    /// Older approved comments exist beyond `rows`.
    pub more: bool,
    /// Which page of comments `rows` is (1: the newest).
    pub page: usize,
}

/// The comment section, or `None` when it is closed with nothing approved: no section at
/// all, so an empty "Comments" heading never reads as an open thread (#448).
#[must_use]
pub fn view(input: ViewInput) -> Option<Comments> {
    if !input.switched_on && input.rows.is_empty() {
        return None;
    }
    let open = !input.turnstile_key.is_empty();
    let count = input.rows.len();
    let names: HashMap<i64, &str> = input
        .rows
        .iter()
        .map(|c| (c.id.0, c.author_name.as_str()))
        .collect();
    let item = |c: &Comment| CommentItem {
        id: c.id.0,
        author: c.author_name.clone(),
        owner: c.links.author_user_id.is_some(),
        // The store keeps milliseconds; dates are formatted from seconds.
        created_at: c.created_at.div_euclid(1000),
        // Rows from before 0004_comment_html.sql have no stored HTML.
        html: c
            .body_html
            .clone()
            .unwrap_or_else(|| render_comment(&c.body).html),
        edited: c.edited_at.is_some(),
        reply_to: match (c.links.reply_to_id, c.parent_id) {
            (Some(to), Some(root)) if to != root => names
                .get(&to.0)
                .map(|n| (*n).to_owned())
                .unwrap_or_default(),
            _ => String::new(),
        },
        replies: Vec::new(),
    };
    // A reply nests under its root when the root is on the page; one whose root is older than
    // the shown window stands as a root of its own, so no approved comment is lost.
    let mut items: Vec<CommentItem> = Vec::new();
    let mut at: HashMap<i64, usize> = HashMap::new();
    for c in &input.rows {
        if let Some(root) = c.parent_id.and_then(|p| at.get(&p.0).copied()) {
            items[root].replies.push(item(c));
        } else {
            at.insert(c.id.0, items.len());
            items.push(item(c));
        }
    }
    Some(Comments {
        open,
        items,
        count,
        action_url: input.action_url,
        turnstile_key: input.turnstile_key,
        subscribe: open && input.subscribe,
        max_length: BODY_MAX,
        name_max_length: NAME_MAX,
        max_links: LINKS_MAX,
        more: input.more,
        page: input.page,
        older_url: String::new(),
        newer_url: String::new(),
    })
}
