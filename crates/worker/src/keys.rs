//! Every core locale key the Worker asks for from Rust, kept in one place by convention.
//! `scripts/check` reads every `key!("...")` in this crate and fails if one is missing from
//! `locales/en.toml`.

use plumblog_i18n::{Key, key};

/// Plain-text body of a 500 page.
pub const PAGE_FAILED: Key = key!("error.page_failed");

/// Site title until the owner sets one.
pub const SITE_TITLE_FALLBACK: Key = key!("site.title_fallback");

/// Plain-text body of a 404 where no theme page applies.
pub const PAGE_NOT_FOUND: Key = key!("error.page_not_found");

/// Plain-text body of a 429 for an anonymous search over the per-minute limit.
pub const SEARCH_RATE_LIMITED: Key = key!("error.search_rate_limited");

/// Heading of the post list in llms.txt.
pub const LLMS_POSTS: Key = key!("llms.posts");

/// Admin window title and installed app name; `{site}` is the site title.
pub const ADMIN_TITLE: Key = key!("admin.title");

/// Name of the installed app's "new post" shortcut (the shell has only the bare `[admin]` text, so it has its own copy of the words).
pub const ADMIN_POSTS_NEW: Key = key!("admin.shortcut_new_post");

/// Name of the installed app's "comments" shortcut.
pub const ADMIN_NAV_COMMENTS: Key = key!("admin.shortcut_comments");

/// Shown when the browser runs no JavaScript.
pub const ADMIN_NOSCRIPT: Key = key!("admin.noscript");

/// Body of a 404 for a missing admin file (a script, stylesheet or chunk).
pub const ADMIN_NOT_FOUND: Key = key!("admin.file_not_found");

/// Reply subscription link pages (`comments::links`): the confirm page's title and heading.
pub const SUB_CONFIRM_TITLE: Key = key!("subscription.confirm_title");
/// What the confirm button does.
pub const SUB_CONFIRM_TEXT: Key = key!("subscription.confirm_text");
pub const SUB_CONFIRM_BUTTON: Key = key!("subscription.confirm_button");
/// After the confirm button.
pub const SUB_CONFIRMED: Key = key!("subscription.confirmed");
/// The unsubscribe page's title and heading.
pub const SUB_STOP_TITLE: Key = key!("subscription.unsubscribe_title");
/// What the unsubscribe button does.
pub const SUB_STOP_TEXT: Key = key!("subscription.unsubscribe_text");
pub const SUB_STOP_BUTTON: Key = key!("subscription.unsubscribe_button");
/// After the unsubscribe button (or a mail client's one-click unsubscribe).
pub const SUB_STOPPED: Key = key!("subscription.unsubscribed");
/// The one neutral answer for any link that does not work: never says whether an address exists.
pub const SUB_GONE: Key = key!("subscription.gone");
