use plumblog_model::Result;
use plumblog_store::{PluginResultRow, PluginResultStore};

use super::{D1Store, text};

/// Probes the primary key (plugin, key) for each pair: at most a few plugins times two keys.
fn find_sql(plugins: usize, keys: usize) -> String {
    let marks = |n: usize| vec!["?"; n].join(", ");
    format!(
        "SELECT plugin, key, value_json FROM plugin_results \
         WHERE plugin IN ({}) AND key IN ({})",
        marks(plugins),
        marks(keys)
    )
}

impl PluginResultStore for D1Store {
    // 1 query, only on a site with a switched-on server part.
    async fn plugin_results(
        &self,
        plugins: &[&str],
        keys: &[&str],
    ) -> Result<Vec<PluginResultRow>> {
        if plugins.is_empty() || keys.is_empty() {
            return Ok(Vec::new());
        }
        let params: Vec<_> = plugins.iter().chain(keys).map(|v| text(v)).collect();
        let s = self.stmt(
            "plugin_results",
            &find_sql(plugins.len(), keys.len()),
            &params,
        )?;
        self.rows(s)
            .await?
            .into_iter()
            .map(|mut r| {
                Ok(PluginResultRow {
                    plugin: r.text()?,
                    key: r.text()?,
                    value_json: r.text()?,
                })
            })
            .collect()
    }
}
