//! The blog Worker's side of plugin server parts (decision 2026-12-13-plugin-worker,
//! docs/architecture/plugin-server.md): events to the plugin Worker bound as `JOBS`, the
//! permissioned API it calls back on, results stored for pages, and the owner's uninstall.

mod api;
pub mod cron;
mod log;
mod parts;
mod pending;
pub mod plan;
mod request;
mod rpc;
mod save;
mod uninstall;
pub use store::{claim_removal, plugin_versions, release_removal};
pub use uninstall::{before_remove, before_version, carried, live, uninstall};
mod send;
pub(crate) mod store;

pub(crate) use api::deploy_lines;
pub(crate) use save::take;
pub use save::{Saved, after};
