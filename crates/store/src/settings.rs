//! Site settings, theme/plugin options and plugin state (`settings`, `extension_options`,
//! `plugins`). Values are JSON the store never parses.

use plumblog_model::{Result, stable_codes};

stable_codes! {
    /// Stored in `extension_options.owner_kind`.
    pub enum OptionOwner {
        Theme => "theme",
        Plugin => "plugin",
    }
}

/// A row of `plugins`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginState {
    pub id: String,
    pub enabled: bool,
    /// `None` unless the plugin was disabled automatically.
    pub disabled_reason: Option<String>,
    pub updated_at: i64,
}

/// What a reader page needs besides content: the active theme's stored options and, in id
/// order, every enabled plugin with its stored options.
pub type RenderOptions = (Vec<(String, String)>, Vec<(String, Vec<(String, String)>)>);

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait SettingsStore {
    /// `(key, value_json)` ordered by key.
    async fn all_settings(&self) -> Result<Vec<(String, String)>>;
    /// Newest `updated_at` (ms) of any setting, `None` when there are none: the site's last
    /// real change time, for a feed with no posts. 1 query.
    async fn settings_updated_at(&self) -> Result<Option<i64>>;
    async fn get_setting(&self, key: &str) -> Result<Option<String>>;
    /// The `value_json` of each of `keys`, in that order (`None` when not set). One query on
    /// D1; this default reads them one by one.
    async fn get_settings(&self, keys: &[&str]) -> Result<Vec<Option<String>>> {
        let mut out = Vec::with_capacity(keys.len());
        for k in keys {
            out.push(self.get_setting(k).await?);
        }
        Ok(out)
    }
    /// Upsert; bumps the content version. `AnonymityOn` for `site_timezone` while anonymity
    /// mode is on (migration 0027's trigger; nothing written).
    async fn put_setting(&self, key: &str, value_json: &str, now: i64) -> Result<()>;
    /// Absent key is Ok and does not bump; otherwise bumps.
    async fn delete_setting(&self, key: &str) -> Result<()>;
    /// `(key, value_json)` of one theme or plugin, ordered by key.
    async fn options(&self, owner: OptionOwner, owner_id: &str) -> Result<Vec<(String, String)>>;
    /// Upsert; bumps the content version.
    async fn put_option(
        &self,
        owner: OptionOwner,
        owner_id: &str,
        key: &str,
        value_json: &str,
        now: i64,
    ) -> Result<()>;
    /// Deletes every option of one theme or plugin; returns how many; bumps if any.
    async fn delete_options(&self, owner: OptionOwner, owner_id: &str) -> Result<u64>;
    /// Theme options and the options of the enabled plugins among `bundled` (the plugin names
    /// the Worker ships; stored rows of any other plugin are not read). The default composes the
    /// reads above; D1 overrides it with one statement, because every uncached page pays this
    /// read and the cron's subrequest budget counts it. With no bundled plugin only the theme
    /// is read.
    async fn render_options(&self, theme: &str, bundled: &[&str]) -> Result<RenderOptions> {
        let theme_options = self.options(OptionOwner::Theme, theme).await?;
        let mut plugins = Vec::new();
        if bundled.is_empty() {
            return Ok((theme_options, plugins));
        }
        for p in self.list_plugins().await? {
            if p.enabled && bundled.contains(&p.id.as_str()) {
                let options = self.options(OptionOwner::Plugin, &p.id).await?;
                plugins.push((p.id, options));
            }
        }
        Ok((theme_options, plugins))
    }
    /// Ordered by id.
    async fn list_plugins(&self) -> Result<Vec<PluginState>>;
    /// Upsert; bumps the content version.
    async fn put_plugin(&self, plugin: PluginState) -> Result<()>;
}
