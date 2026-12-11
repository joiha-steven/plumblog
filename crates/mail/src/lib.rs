//! Outgoing mail messages, with no I/O (docs/architecture/mail.md). Core mail is plain text,
//! written from locale keys; the Worker (`crates/worker/src/mail`) sends it and owns the policy
//! of when. Today there is one message: the owner's digest of comments waiting for review.

mod digest;
pub mod keys;

pub use digest::{DIGEST_ITEMS, Digest, DigestItem, build_digest, valid_address};
