//! What a loaded plugin's `[server]` table says, for the admin and the routes that redeploy
//! the plugin Worker.

use super::Theme;
use plumblog_model::plugin_server::ServerManifest;

/// A loaded plugin that has a `[server]` table, sound or not.
pub struct PluginServer<'a> {
    /// The table as far as it reads; `None` when it cannot be read at all.
    pub declared: Option<&'a ServerManifest>,
    /// Whether the plugin Worker may run it (no fault, no fatal problem).
    pub usable: bool,
    /// `[capabilities] hosts`: what the plugin's browser part reaches.
    pub browser_hosts: &'a [String],
}

impl Theme {
    /// The server part of plugin `name`; `None` when it has no `[server]` table.
    #[must_use]
    pub fn plugin_server(&self, name: &str) -> Option<PluginServer<'_>> {
        let p = self.shared.plugins.iter().find(|p| p.name == name)?;
        let declared = p.server.declared();
        if declared.is_none() && p.server.fault().is_none() {
            return None;
        }
        Some(PluginServer {
            declared,
            usable: p.server.usable().is_some(),
            browser_hosts: &p.hosts,
        })
    }
}
