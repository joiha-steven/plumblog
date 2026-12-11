use std::collections::HashMap;

use plumblog_model::api::THIS_YEAR_SETTING;
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{OptionOwner, PluginState, RenderOptions, SettingsStore};

use super::{D1Store, Failure, Row, Stmt, flag, int, opt_text, storage, text};

fn pair(r: &mut Row) -> Result<(String, String)> {
    Ok((r.text()?, r.text()?))
}

impl D1Store {
    /// The batch of `put_setting` and whether it starts with a guard. Off serves each live post
    /// at `/<slug>`: a write that leaves multilang off (a switch to off, a new main language)
    /// may not leave two groups at one slug, even when a save went live after the API's check.
    /// The guard is first in the batch and decides inside it whether the write changes anything
    /// (`slugs_free_guard`).
    pub(super) fn put_setting_stmts(
        &self,
        key: &str,
        value_json: &str,
        now: i64,
    ) -> Result<(Vec<Stmt>, bool)> {
        let up = self.stmt(
            "put_setting",
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?, ?, ?) \
             ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, \
             updated_at = excluded.updated_at",
            &[text(key), text(value_json), int(now)?],
        )?;
        let guard = self.slugs_free_guard(key, Some(value_json))?;
        let guarded = guard.is_some();
        let mut stmts: Vec<Stmt> = guard.into_iter().collect();
        stmts.push(up);
        Ok((stmts, guarded))
    }

    async fn settings_batch(
        &self,
        what: &'static str,
        stmts: Vec<Stmt>,
        guarded: bool,
    ) -> Result<()> {
        match self.batch_guarded(what, stmts).await {
            Ok(_) => Ok(()),
            Err(Failure::Guard) if guarded => {
                worker::console_log!(
                    "{what} refused by its guard: a post went live at a slug another post \
                     holds, or at a router-owned one, while this was saved"
                );
                Err(Error::new(
                    ErrorCode::MultilangSlugClash,
                    "a post went live at a slug another post holds (or one the site uses) \
                     while this was saved; save again to see which",
                ))
            }
            Err(Failure::Guard) => Err(storage(what, "guard fired in a batch without a guard")),
            Err(Failure::Error(e)) => Err(e),
        }
    }

    /// Stores the daily job's `this_year` (JSON number or null) only when it changed, in one
    /// write: an unchanged value writes nothing, so the content version moves only at the two
    /// New Year changes (`plumblog_model::zone::settled_year`).
    ///
    /// # Errors
    /// The write's storage error; the daily job logs it and the next day's run retries.
    pub async fn put_this_year(&self, year: Option<i32>, now: i64) -> Result<()> {
        let s = self.this_year_stmt(year, now)?;
        self.exec(s).await.map(drop)
    }

    /// [`Self::put_this_year`]'s statement, for a batch of its own or another's.
    fn this_year_stmt(&self, year: Option<i32>, now: i64) -> Result<Stmt> {
        let value = year.map_or_else(|| "null".to_owned(), |y| y.to_string());
        self.stmt(
            "put_this_year",
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?, ?, ?) \
             ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, \
             updated_at = excluded.updated_at WHERE value_json IS NOT excluded.value_json",
            &[text(THIS_YEAR_SETTING), text(&value), int(now)?],
        )
    }
}

impl SettingsStore for D1Store {
    // 1 query (every page).
    async fn all_settings(&self) -> Result<Vec<(String, String)>> {
        let s = self.stmt(
            "all_settings",
            "SELECT key, value_json FROM settings ORDER BY key",
            &[],
        )?;
        self.rows(s).await?.iter_mut().map(pair).collect()
    }

    // 1 query.
    async fn settings_updated_at(&self) -> Result<Option<i64>> {
        let s = self.stmt(
            "settings_updated_at",
            // `this_year` is the calendar's, not an edit of the site's.
            "SELECT MAX(updated_at) FROM settings WHERE key != ?",
            &[text(THIS_YEAR_SETTING)],
        )?;
        match self.row(s).await? {
            Some(mut r) => r.opt_int(),
            None => Ok(None),
        }
    }

    // 1 query.
    async fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let s = self.stmt(
            "get_setting",
            "SELECT value_json FROM settings WHERE key = ?",
            &[text(key)],
        )?;
        self.row(s).await?.map(|mut r| r.text()).transpose()
    }

    // 1 query, whatever the number of keys (a page reads a few switches at once).
    async fn get_settings(&self, keys: &[&str]) -> Result<Vec<Option<String>>> {
        let marks = vec!["?"; keys.len()].join(", ");
        let args: Vec<_> = keys.iter().map(|k| text(k)).collect();
        let sql = format!("SELECT key, value_json FROM settings WHERE key IN ({marks})");
        let s = self.stmt("get_settings", &sql, &args)?;
        let mut out = vec![None; keys.len()];
        for mut r in self.rows(s).await? {
            let k = r.text()?;
            let v = r.text()?;
            if let Some(i) = keys.iter().position(|x| *x == k) {
                out[i] = Some(v);
            }
        }
        Ok(out)
    }

    async fn put_setting(&self, key: &str, value_json: &str, now: i64) -> Result<()> {
        let (stmts, guarded) = self.put_setting_stmts(key, value_json, now)?;
        self.settings_batch("put_setting", stmts, guarded).await
    }

    async fn delete_setting(&self, key: &str) -> Result<()> {
        let del = self.stmt(
            "delete_setting",
            "DELETE FROM settings WHERE key = ?",
            &[text(key)],
        )?;
        // A delete of `multilang` or `site_lang` can turn the site off (or change its main
        // language while off): checked in the write like a put.
        let guard = self.slugs_free_guard(key, None)?;
        let guarded = guard.is_some();
        let mut stmts: Vec<Stmt> = guard.into_iter().collect();
        stmts.push(del);
        self.settings_batch("delete_setting", stmts, guarded).await
    }

    // 1 query (render: options of the active theme or a plugin).
    async fn options(&self, owner: OptionOwner, owner_id: &str) -> Result<Vec<(String, String)>> {
        let s = self.stmt(
            "options",
            "SELECT key, value_json FROM extension_options WHERE owner_kind = ? AND owner_id = ? \
             ORDER BY key",
            &[text(owner.as_str()), text(owner_id)],
        )?;
        self.rows(s).await?.iter_mut().map(pair).collect()
    }

    // 1 query: the theme's options, the options of enabled plugins among `bundled`, and one
    // marker row per such plugin (so a plugin with no options still shows up). Names are bound
    // as parameters. With none bundled the `plugins` table is not touched.
    // Row order: markers, plugin options, theme.
    async fn render_options(&self, theme: &str, bundled: &[&str]) -> Result<RenderOptions> {
        let mut params = vec![text(theme)];
        let sql = if bundled.is_empty() {
            "SELECT owner_kind, owner_id, key, value_json FROM extension_options \
             WHERE owner_kind = 'theme' AND owner_id = ? ORDER BY 1, 2, 3"
                .to_owned()
        } else {
            let marks = vec!["?"; bundled.len()].join(", ");
            params.extend(bundled.iter().map(|n| text(n)));
            params.extend(bundled.iter().map(|n| text(n)));
            format!(
                "SELECT owner_kind, owner_id, key, value_json FROM extension_options \
                 WHERE (owner_kind = 'theme' AND owner_id = ?) \
                 OR (owner_kind = 'plugin' AND owner_id IN ({marks}) \
                     AND owner_id IN (SELECT id FROM plugins WHERE enabled = 1)) \
                 UNION ALL SELECT 'enabled', id, '', '' FROM plugins \
                 WHERE enabled = 1 AND id IN ({marks}) ORDER BY 1, 2, 3"
            )
        };
        let s = self.stmt("render_options", &sql, &params)?;
        let mut theme_options = Vec::new();
        let mut plugins: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for r in &mut self.rows(s).await? {
            let (kind, id, key, value) = (r.text()?, r.text()?, r.text()?, r.text()?);
            match kind.as_str() {
                "enabled" => plugins.push((id, Vec::new())),
                "plugin" => {
                    if let Some((_, o)) = plugins.iter_mut().find(|(p, _)| *p == id) {
                        o.push((key, value));
                    }
                }
                _ => theme_options.push((key, value)),
            }
        }
        Ok((theme_options, plugins))
    }

    async fn put_option(
        &self,
        owner: OptionOwner,
        owner_id: &str,
        key: &str,
        value_json: &str,
        now: i64,
    ) -> Result<()> {
        let up = self.stmt(
            "put_option",
            "INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) \
             VALUES (?, ?, ?, ?, ?) ON CONFLICT (owner_kind, owner_id, key) DO UPDATE SET \
             value_json = excluded.value_json, updated_at = excluded.updated_at",
            &[
                text(owner.as_str()),
                text(owner_id),
                text(key),
                text(value_json),
                int(now)?,
            ],
        )?;
        // The settled year rides along, as the daily run would store it: the toggle works at
        // once on a site that never had a daily run, and a year left stale by a stopped run is
        // replaced. Near New Year (no settled year) nothing is written; an unchanged value
        // writes nothing either (no version bump of its own).
        let mut writes = vec![up];
        if let Some(year) = plumblog_model::zone::settled_year(now / 1000) {
            writes.push(self.this_year_stmt(Some(year), now)?);
        }
        self.batch("put_option", writes).await.map(drop)
    }

    async fn delete_options(&self, owner: OptionOwner, owner_id: &str) -> Result<u64> {
        let del = self.stmt(
            "delete_options",
            // RETURNING counts the options: D1's change count adds the version bump (0039).
            "DELETE FROM extension_options WHERE owner_kind = ? AND owner_id = ? RETURNING key",
            &[text(owner.as_str()), text(owner_id)],
        )?;
        let results = self.batch("delete_options", vec![del]).await?;
        let gone: Vec<HashMap<String, String>> = results[0]
            .results()
            .map_err(|e| storage("delete_options", &e.to_string()))?;
        Ok(gone.len() as u64)
    }

    // 1 query.
    async fn list_plugins(&self) -> Result<Vec<PluginState>> {
        let s = self.stmt(
            "list_plugins",
            "SELECT id, enabled, disabled_reason, updated_at FROM plugins ORDER BY id",
            &[],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(PluginState {
                    id: r.text()?,
                    enabled: r.flag()?,
                    disabled_reason: r.opt_text()?,
                    updated_at: r.int()?,
                })
            })
            .collect()
    }

    async fn put_plugin(&self, plugin: PluginState) -> Result<()> {
        let up = self.stmt(
            "put_plugin",
            "INSERT INTO plugins (id, enabled, disabled_reason, updated_at) VALUES (?, ?, ?, ?) \
             ON CONFLICT (id) DO UPDATE SET enabled = excluded.enabled, \
             disabled_reason = excluded.disabled_reason, updated_at = excluded.updated_at",
            &[
                text(&plugin.id),
                flag(plugin.enabled),
                opt_text(plugin.disabled_reason.as_deref()),
                int(plugin.updated_at)?,
            ],
        )?;
        self.batch("put_plugin", vec![up]).await.map(drop)
    }
}

/// The plugin route's own writes (`api::v1::settings::plugin_put`), next to the store trait.
impl D1Store {
    /// Writes a toggle and returns the `updated_at` it stored: `plugin.updated_at` (the
    /// request's clock), or one more than the row's last value if that is not later. So every
    /// write to a row stores its own value, even two in the same millisecond, and a failed
    /// enable can tell whether D1 still holds its write (`undo_enable`). 2 queries.
    pub(crate) async fn toggle_plugin(&self, plugin: &PluginState) -> Result<i64> {
        let up = self.stmt(
            "toggle_plugin",
            "INSERT INTO plugins (id, enabled, disabled_reason, updated_at) VALUES (?, ?, ?, ?) \
             ON CONFLICT (id) DO UPDATE SET enabled = excluded.enabled, \
             disabled_reason = excluded.disabled_reason, \
             updated_at = MAX(excluded.updated_at, plugins.updated_at + 1) \
             RETURNING updated_at",
            &[
                text(&plugin.id),
                flag(plugin.enabled),
                opt_text(plugin.disabled_reason.as_deref()),
                int(plugin.updated_at)?,
            ],
        )?;
        let results = self.batch("toggle_plugin", vec![up]).await?;
        Self::batch_ints("toggle_plugin", &results[0])?
            .first()
            .and_then(|r| r.get("updated_at").copied())
            .ok_or_else(|| super::storage("toggle_plugin", "RETURNING gave no updated_at"))
    }

    /// Puts `back` in place of a failed enable, only while D1 still holds that enable
    /// (`enabled = 1` and the `updated_at` `toggle_plugin` returned for it). True if it did.
    /// 2 queries.
    pub(crate) async fn undo_enable(&self, back: &PluginState, written: i64) -> Result<bool> {
        let up = self.stmt(
            "undo_enable",
            "UPDATE plugins SET enabled = ?, disabled_reason = ?, \
             updated_at = MAX(?, updated_at + 1) \
             WHERE id = ? AND enabled = 1 AND updated_at = ?",
            &[
                flag(back.enabled),
                opt_text(back.disabled_reason.as_deref()),
                int(back.updated_at)?,
                text(&back.id),
                int(written)?,
            ],
        )?;
        let results = self.batch("undo_enable", vec![up]).await?;
        // One row by id; D1's change count adds rows triggers wrote (migration 0039).
        Ok(Self::changes("undo_enable", &results[0])? > 0)
    }
}
