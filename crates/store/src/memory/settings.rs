use plumblog_model::Result;

use super::{MemoryStore, count};
use crate::{OptionOwner, PluginState, SettingsStore};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl SettingsStore for MemoryStore {
    async fn all_settings(&self) -> Result<Vec<(String, String)>> {
        Ok(self.read(|s| {
            s.settings
                .iter()
                .map(|(k, (v, _))| (k.clone(), v.clone()))
                .collect()
        }))
    }

    async fn settings_updated_at(&self) -> Result<Option<i64>> {
        Ok(self.read(|s| s.settings.values().map(|(_, at)| *at).max()))
    }

    async fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.read(|s| s.settings.get(key).map(|(v, _)| v.clone())))
    }

    async fn put_setting(&self, key: &str, value_json: &str, now: i64) -> Result<()> {
        self.write(|s| {
            // Migration 0027's trigger: no time zone while anonymity mode is on.
            if key == crate::anonymity::ZONE_SETTING && s.anonymous() {
                return Err(plumblog_model::Error::new(
                    plumblog_model::ErrorCode::AnonymityOn,
                    "site_timezone: anonymity mode is on",
                ));
            }
            let old = s
                .settings
                .insert(key.to_owned(), (value_json.to_owned(), now));
            // As D1's triggers (migration 0039): a new value of a key readers see.
            if crate::setting_moves_version(key) && old.is_none_or(|(v, _)| v != value_json) {
                s.bump();
            }
            Ok(())
        })
    }

    async fn delete_setting(&self, key: &str) -> Result<()> {
        self.write(|s| {
            if s.settings.remove(key).is_some() && crate::setting_moves_version(key) {
                s.bump();
            }
            Ok(())
        })
    }

    async fn options(&self, owner: OptionOwner, owner_id: &str) -> Result<Vec<(String, String)>> {
        Ok(self.read(|s| {
            s.options
                .iter()
                .filter(|((o, id, _), _)| *o == owner.as_str() && id == owner_id)
                .map(|((_, _, k), (v, _))| (k.clone(), v.clone()))
                .collect()
        }))
    }

    async fn put_option(
        &self,
        owner: OptionOwner,
        owner_id: &str,
        key: &str,
        value_json: &str,
        now: i64,
    ) -> Result<()> {
        self.write(|s| {
            let old = s.options.insert(
                (owner.as_str(), owner_id.to_owned(), key.to_owned()),
                (value_json.to_owned(), now),
            );
            // As D1's options trigger (migration 0039): a new value only.
            if old.is_none_or(|(v, _)| v != value_json) {
                s.bump();
            }
            // As D1's put_option batch: the settled year rides along, written only when it
            // differs from the stored one (the settings trigger then bumps the version).
            if let Some(year) = plumblog_model::zone::settled_year(now / 1000) {
                let year = year.to_string();
                let key = plumblog_model::api::THIS_YEAR_SETTING;
                if s.settings.get(key).is_none_or(|(v, _)| *v != year) {
                    s.settings.insert(key.to_owned(), (year, now));
                    s.bump();
                }
            }
            Ok(())
        })
    }

    async fn delete_options(&self, owner: OptionOwner, owner_id: &str) -> Result<u64> {
        self.write(|s| {
            let before = s.options.len();
            s.options
                .retain(|(o, id, _), _| !(*o == owner.as_str() && id == owner_id));
            let n = before - s.options.len();
            if n > 0 {
                s.bump();
            }
            Ok(count(n))
        })
    }

    async fn list_plugins(&self) -> Result<Vec<PluginState>> {
        Ok(self.read(|s| s.plugins.values().cloned().collect()))
    }

    async fn put_plugin(&self, plugin: PluginState) -> Result<()> {
        self.write(|s| {
            let on = plugin.enabled;
            let old = s.plugins.insert(plugin.id.clone(), plugin);
            // As D1's plugins trigger (migration 0039): readers see only whether it runs.
            if old.is_none_or(|p| p.enabled != on) {
                s.bump();
            }
            Ok(())
        })
    }
}
