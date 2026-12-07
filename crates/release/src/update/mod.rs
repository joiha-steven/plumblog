//! The admin updater's decisions, without I/O: the Worker fetches, stores and calls the
//! Cloudflare API; everything it decides comes from here, so it is tested on the host
//! (docs/ARCHITECTURE.md, Release; decision 2026-12-07-admin-update).
//!
//! The browser drives the run, one [`Step`] per request, and the [`Run`] lives in R2 between
//! requests:
//!
//! 1. `verify_sums`: `SHA256SUMS` and its signatures; [`gate`] without the index.
//! 2. `fetch_index`: the index JSON; [`gate`] again, with it.
//! 3. `fetch_blob`: into R2, which checks the SHA-256 from the index.
//! 4. `assets_session` with [`manifest`]; [`check_buckets`] on the reply.
//! 5. `upload_assets`, repeated: [`plan_batch`], then [`assets_body`].
//! 6. `bookmark`: D1 Time Travel, before any migration.
//! 7. `migrate`, repeated: [`next_migration`], split by [`crate::sql::split`], plus
//!    [`RECORD_SQL`], as one `D1.batch`.
//! 8. `upload_version`: [`metadata`], then [`version_body`].
//! 9. `deploy_canary`: [`canary_body`].
//! 10. `health`, repeated: [`OVERRIDE_HEADER`] with [`override_value`]; [`health`] decides.
//! 11. `promote`: [`promote_body`]. A failed run rolls back with [`rollback_body`] and offers
//!     the bookmark.
//! 12. `cleanup`: the pack files leave R2.

mod deploy;
mod gate;
mod multipart;
mod plan;
mod run;
mod version;

pub use deploy::{
    HEALTH_PASSES, HEALTH_PATH, HEALTH_WINDOW_MS, Health, HealthCheck, MAX_HEALTH_TRIES,
    OVERRIDE_HEADER, VERSION_HEADER, canary_body, health, override_value, promote_body,
    rollback_body,
};
pub use gate::{Blocked, Gate, Refusal, gate};
pub use multipart::{
    ASSETS_QUERY, Body, PART_END, Part, Source, assets_body, is_boundary, version_body,
};
pub use plan::{
    Batch, RECORD_SQL, UnknownHash, check_buckets, manifest, next_migration, pending, plan_batch,
};
pub use run::{Code, Detail, Run, RunError, RunView, STALL_MS, Status, Step};
pub use version::{
    ACCOUNT_BINDING, KEEP_BINDINGS, MetaError, REQUIRED, SCRIPT_BINDING, UPLOAD_QUERY, metadata,
};

/// Files per asset upload request on the free plan (its 10 ms of CPU: about 1 ms per file).
pub const FREE_BATCH_FILES: usize = 5;
/// Where the Worker keeps the run and the pack in its R2 bucket; media listings and cleanup
/// must skip it.
pub const STATE_PREFIX: &str = "_plumblog/update/";

#[cfg(test)]
mod tests;
