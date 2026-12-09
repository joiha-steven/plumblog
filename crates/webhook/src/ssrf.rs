//! Which URLs a webhook may call. The policy itself is `plumblog_model::ssrf`, shared with the
//! package update check so there is one set of rules; this re-exports it under its old path.

pub use plumblog_model::ssrf::{Blocked, Policy, Target, check};
