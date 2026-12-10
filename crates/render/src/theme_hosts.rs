//! What a render hands the Worker besides the page: [`Report`], and the comment that names the
//! enabled plugins' declared hosts (read by `pages/script_policy.rs`). A child module of
//! `theme` so it can read the theme's private fields.

use super::Theme;

/// Starts the comment that names the enabled plugins' declared hosts at the end of a page.
pub const SCRIPT_HOSTS_MARK: &str = "<!--pb-script-hosts:";

/// One render and what the Worker should log about it.
#[derive(Debug)]
pub struct Report {
    pub html: String,
    /// `(lang, key)` asked for and found in no locale, each once (`i18n.missing_key`).
    pub missing: Vec<(String, String)>,
    /// Plugin partials left out of this page, one line each (`plugin.broken ...`).
    pub problems: Vec<String>,
}

impl Theme {
    /// `html` with, at its very end, the hosts the enabled plugins declare, as a comment the
    /// Worker reads and removes before serving (`pages/script_policy.rs`): the reader script
    /// policy lets scripts load from them.
    pub(super) fn with_script_hosts(&self, mut html: String) -> String {
        let mut hosts: Vec<&str> = Vec::new();
        for active in &self.look.plugins {
            if let Some(info) = self.shared.plugins.iter().find(|i| i.name == active.name) {
                hosts.extend(info.hosts.iter().map(String::as_str));
            }
        }
        hosts.sort_unstable();
        hosts.dedup();
        if !hosts.is_empty() {
            html.push_str(SCRIPT_HOSTS_MARK);
            html.push_str(&hosts.join(","));
            html.push_str("-->");
        }
        html
    }
}
