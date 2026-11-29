-- plumblog schema v13: built-in analytics (docs/ARCHITECTURE.md, Analytics).
-- stats_daily keeps per-day rollups (written by the nightly run) for ranges older than the
-- Analytics Engine dataset's 3 months; one row per (day, kind, key), so a re-run of a day
-- overwrites its rows instead of adding to them. The daily visitor salt is not here: it is an
-- R2 object (stats/salt/<day>), so a hit makes no D1 query and a backup never holds it.
--
-- Only a new table; no existing row is read or changed. IF NOT EXISTS makes a re-run a no-op.
-- Rollback: DROP TABLE stats_daily; a Worker from before does not name it.
CREATE TABLE IF NOT EXISTS stats_daily (
  day TEXT NOT NULL,
  kind TEXT NOT NULL,
  key TEXT NOT NULL,
  visitors INTEGER NOT NULL DEFAULT 0,
  views INTEGER NOT NULL DEFAULT 0,
  depth_views INTEGER NOT NULL DEFAULT 0,
  reached_25 INTEGER NOT NULL DEFAULT 0,
  reached_50 INTEGER NOT NULL DEFAULT 0,
  reached_75 INTEGER NOT NULL DEFAULT 0,
  reached_100 INTEGER NOT NULL DEFAULT 0,
  engaged_ms_median INTEGER,
  PRIMARY KEY (day, kind, key)
) WITHOUT ROWID;
