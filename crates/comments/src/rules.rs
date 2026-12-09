//! The rules every caller shares: limits, the form check, when a post is open, who may moderate.

use crate::CommentStatus;
use plumblog_markdown::render_comment;
use plumblog_model::{Error, ErrorCode, Permission, Result, Role, UserId, stable_codes};

/// Longest display name, in characters after trimming.
pub const NAME_MAX: usize = 60;
/// Longest comment, in characters after trimming.
pub const BODY_MAX: usize = 5000;
/// Most links in one comment, allowed or not: more is link spam.
pub const LINKS_MAX: usize = 30;
/// Site setting (JSON `true`/`false`) behind the admin's Comments switch; absent means on.
/// Named `site_*` because the settings API refuses keys with a dot.
pub const SETTING_ENABLED: &str = "site_comments";

/// A comment that passed the limits: what gets stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub name: String,
    /// The reader's Markdown, line breaks normalised and trimmed. `submit` in the store renders it once
    /// into `body_html`.
    pub body: String,
}

/// Characters that draw nothing, so they could blank a display name or hide inside one
/// ("Ann" + a tag character shows as "Ann"): every format character (`General_Category` Cf:
/// bidi controls, zero-width characters, soft hyphen, BOM, tags...), the other
/// `Default_Ignorable_Code_Point` code points (fillers, variation selectors, the combining
/// grapheme joiner, reserved ranges), and U+2800, which is not ignorable but renders as a blank
/// cell. Sorted, merged ranges for Unicode 18.0; the `invisible_table_matches_unicode` test
/// rebuilds the set from the Unicode tables (a dev-dependency) so it cannot drift: when the
/// test crate moves to a new Unicode version, regenerate this from the test's failure message.
pub(crate) const INVISIBLE: &[(char, char)] = &[
    ('\u{ad}', '\u{ad}'),
    ('\u{34f}', '\u{34f}'),
    ('\u{600}', '\u{605}'),
    ('\u{61c}', '\u{61c}'),
    ('\u{6dd}', '\u{6dd}'),
    ('\u{70f}', '\u{70f}'),
    ('\u{890}', '\u{891}'),
    ('\u{8e2}', '\u{8e2}'),
    ('\u{115f}', '\u{1160}'),
    ('\u{17b4}', '\u{17b5}'),
    ('\u{180b}', '\u{180f}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{206f}'),
    ('\u{2800}', '\u{2800}'),
    ('\u{3164}', '\u{3164}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{ffa0}', '\u{ffa0}'),
    ('\u{fff0}', '\u{fffb}'),
    ('\u{110bd}', '\u{110bd}'),
    ('\u{110cd}', '\u{110cd}'),
    ('\u{13430}', '\u{1343f}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0000}', '\u{e0fff}'),
];

/// Whether `c` draws nothing: a control (Cc) or in [`INVISIBLE`]. The body keeps such
/// characters (the theme isolates its direction).
pub(crate) fn invisible(c: char) -> bool {
    c.is_control()
        || INVISIBLE
            .binary_search_by(|&(lo, hi)| {
                if hi < c {
                    std::cmp::Ordering::Less
                } else if lo > c {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
}

/// Checks the reader's form fields.
///
/// # Errors
/// `comments.name_invalid` (1-60 visible characters), `comments.body_invalid` (1-5000
/// characters) or `comments.too_many_links` (more than 30).
pub fn check(name: &str, body: &str) -> Result<Checked> {
    let name = name
        .chars()
        .filter(|c| !invisible(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if !(1..=NAME_MAX).contains(&name.chars().count()) {
        return Err(Error::new(ErrorCode::CommentName, "name length"));
    }
    // Browsers send textarea line breaks as CRLF; count and store one character per break.
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    let body = body.trim();
    if !(1..=BODY_MAX).contains(&body.chars().count()) {
        return Err(Error::new(ErrorCode::CommentBody, "body length"));
    }
    let links = render_comment(body).links;
    if links > LINKS_MAX {
        return Err(Error::new(
            ErrorCode::CommentLinks,
            format!("{links} links"),
        ));
    }
    Ok(Checked {
        name,
        body: body.to_owned(),
    })
}

/// Whether readers may comment now: the site switch is on, the post is published and its own
/// switch is on. No auto-close. The caller reads `published` and `post_enabled` off its post.
#[must_use]
pub fn is_open(site_enabled: bool, published: bool, post_enabled: bool) -> bool {
    site_enabled && published && post_enabled
}

stable_codes! {
    /// What a moderator does to a comment; the code is the `status` field of the
    /// `comment.moderated` event.
    pub enum Moderation {
        Approve => "approved",
        Spam => "spam",
        Trash => "trashed",
        Delete => "deleted",
    }
}

/// Who acts, as the session or token resolved them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Actor {
    pub id: UserId,
    pub role: Role,
}

/// Whether `role` holds `permission`.
///
/// # Errors
/// `auth.unauthenticated` without a role, `auth.forbidden` when the role lacks `permission`.
pub fn allowed(role: Option<Role>, permission: Permission) -> Result<()> {
    match role {
        None => Err(Error::new(ErrorCode::Unauthenticated, permission.as_str())),
        Some(r) if r.can(permission) => Ok(()),
        Some(r) => Err(Error::new(
            ErrorCode::Forbidden,
            format!("{} lacks {}", r.as_str(), permission.as_str()),
        )),
    }
}

impl Moderation {
    /// The status this action stores, or `None` for a delete (the row goes).
    #[must_use]
    pub fn target(self) -> Option<CommentStatus> {
        match self {
            Moderation::Approve => Some(CommentStatus::Approved),
            Moderation::Spam => Some(CommentStatus::Spam),
            Moderation::Trash => Some(CommentStatus::Trashed),
            Moderation::Delete => None,
        }
    }
}
