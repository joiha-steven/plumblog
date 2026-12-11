//! Outgoing mail messages, with no I/O (docs/architecture/mail.md). Core mail is plain text,
//! written from locale keys; the Worker (`crates/worker/src/mail`) sends it and owns the policy
//! of when. Two messages: the owner's digest of comments waiting for review, and the confirmation
//! of a reader's reply subscription.

mod confirm;
mod digest;
pub mod keys;
pub mod token;

pub use confirm::build_confirmation;
pub use digest::{DIGEST_ITEMS, Digest, DigestItem, build_digest, valid_address};
