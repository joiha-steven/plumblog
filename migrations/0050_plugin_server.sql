-- Server parts of plugins (decision 2026-12-13-plugin-worker, docs/architecture/plugin-server.md).
-- Additive: two new empty tables, no backfill, no trigger.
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
