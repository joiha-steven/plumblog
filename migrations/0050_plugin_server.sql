-- Server parts of plugins (decision 2026-12-13-plugin-worker, docs/architecture/plugin-server.md).
-- Additive: three new empty tables and the results table's version triggers; no backfill.
--
-- `plugin_results`: what a server part stored for pages, one row per plugin and key (`site` or
-- `post:<id>`). Pages read it like any other row; a reader page never asks the plugin Worker.
-- The primary key is the only lookup (one plugin's keys, one key), so no other index.
CREATE TABLE IF NOT EXISTS plugin_results (
  plugin TEXT NOT NULL,
  key TEXT NOT NULL,
  value_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (plugin, key)
) WITHOUT ROWID;

-- `plugin_dispatch`: per server part, when the cron last sent `hourly` and `daily` (the UTC hour
-- and day start, ms), and its `install` backoff: failures in the current streak and the time of
-- the next try. A row is made the first time the part is seen; a missing row means "never sent".
CREATE TABLE IF NOT EXISTS plugin_dispatch (
  plugin TEXT PRIMARY KEY,
  hourly_at INTEGER NOT NULL DEFAULT 0,
  daily_at INTEGER NOT NULL DEFAULT 0,
  install_failures INTEGER NOT NULL DEFAULT 0,
  install_next_at INTEGER NOT NULL DEFAULT 0
);

-- `plugin_dispatch_seen`: the `site.content_version` the plugin events last planned for. The cron
-- gate (entry.mjs `due`) wakes the wasm for plugins only when a part's slot is due or this differs
-- (a plugin was switched, installed or updated), so a blog without server parts loads no wasm.
CREATE TABLE IF NOT EXISTS plugin_dispatch_seen (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  content_version INTEGER NOT NULL
);

-- A result is shown on pages, so a changed one re-renders them like any reader table's write
-- (the version triggers of 0039; crates/worker/src/d1/version_rules.rs makes the same SQL). An
-- unchanged `results.put` writes no row, so it bumps nothing.
CREATE TRIGGER IF NOT EXISTS version_plugin_results_insert AFTER INSERT ON plugin_results
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER IF NOT EXISTS version_plugin_results_update AFTER UPDATE OF plugin, key, value_json
  ON plugin_results
  WHEN (OLD.plugin IS NOT NEW.plugin OR OLD.key IS NOT NEW.key OR OLD.value_json IS NOT NEW.value_json)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER IF NOT EXISTS version_plugin_results_delete BEFORE DELETE ON plugin_results
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
