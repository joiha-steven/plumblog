//! Outgoing mail messages, with no I/O (docs/architecture/mail.md). Core mail is plain text,
//! written from locale keys; the Worker (`crates/worker/src/mail`) sends it and owns the policy
//! of when. Three messages: the owner's digest of comments waiting for review, the confirmation
//! of a reader's reply subscription, and the notice a subscriber gets when their comment is answered.

mod confirm;
mod digest;
pub mod keys;
mod reply;
pub mod token;

pub use confirm::build_confirmation;
pub use digest::{DIGEST_ITEMS, Digest, DigestItem, build_digest, valid_address};
pub use reply::build_reply_notice;
