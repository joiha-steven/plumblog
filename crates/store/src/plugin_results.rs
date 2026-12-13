//! What plugins' server parts stored for pages (`plugin_results`, migration 0050), read by
//! the reader. The plugin Worker writes them (worker `plugin_events`); pages only read.

use plumblog_model::Result;

/// One stored result: the plugin, its key (`site` or `post:<id>`) and the JSON value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginResultRow {
    pub plugin: String,
    pub key: String,
    pub value_json: String,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait PluginResultStore {
    /// The rows of `plugins` under `keys`, read by (plugin, key) on the primary key. None
    /// and no query when either is empty.
    async fn plugin_results(&self, plugins: &[&str], keys: &[&str])
    -> Result<Vec<PluginResultRow>>;
}
