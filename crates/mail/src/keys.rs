//! Every locale key this crate asks for from Rust, kept in one place by convention.
//! `scripts/check` reads every `key!("...")` here and fails if one is missing from `locales/en.toml`.

use plumblog_i18n::{Key, key};

/// Subject; plural on `{count}` (comments in this mail), `{site}` is the site title.
pub const SUBJECT: Key = key!("mail.comments.subject");
/// First line of the body; plural on `{count}`, `{site}` as above.
pub const INTRO: Key = key!("mail.comments.intro");
/// One listed comment: `{name}` wrote on `{post}`.
pub const ITEM: Key = key!("mail.comments.item");
/// "and N more", for the comments this mail only counts; plural on `{count}`.
pub const MORE: Key = key!("mail.comments.more");
/// The line with the link to the admin's comment queue (`{url}`) and how many wait in all (`{waiting}`).
pub const REVIEW: Key = key!("mail.comments.review");
/// Why the owner gets this mail and how to stop it.
pub const FOOTER: Key = key!("mail.comments.footer");

/// Reply subscriptions' confirmation (`build_confirmation`): `{site}` the site title, `{post}` the post title.
pub const SUB_SUBJECT: Key = key!("mail.subscription.subject");
/// What was asked, naming `{site}` and `{post}` only (never the comment).
pub const SUB_INTRO: Key = key!("mail.subscription.intro");
/// The line above the confirm link.
pub const SUB_CONFIRM: Key = key!("mail.subscription.confirm");
/// Ignoring the mail does nothing.
pub const SUB_IGNORE: Key = key!("mail.subscription.ignore");
/// The unsubscribe link (`{url}`).
pub const SUB_STOP: Key = key!("mail.subscription.stop");

/// A reply notice (`build_reply_notice`): subject, with `{site}`, `{post}` and the replier's `{name}`.
pub const REPLY_SUBJECT: Key = key!("mail.reply.subject");
/// What happened, with `{name}`, `{post}` and `{site}`; the reply's excerpt follows.
pub const REPLY_INTRO: Key = key!("mail.reply.intro");
/// The line with the link to the reply (`{url}`).
pub const REPLY_READ: Key = key!("mail.reply.read");
/// The one-click unsubscribe link (`{url}`).
pub const REPLY_STOP: Key = key!("mail.reply.stop");
