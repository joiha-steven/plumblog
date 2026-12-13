use plumblog_model::Result;

use super::MemoryStore;
use crate::{PluginResultRow, PluginResultStore};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl PluginResultStore for MemoryStore {
    // The memory store runs no plugin Worker, so nothing is ever stored.
    async fn plugin_results(&self, _: &[&str], _: &[&str]) -> Result<Vec<PluginResultRow>> {
        Ok(Vec::new())
    }
}
