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
