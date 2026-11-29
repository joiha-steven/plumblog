-- plumblog schema v13: built-in analytics (docs/ARCHITECTURE.md, Analytics).
-- stats_salt holds the random salt of the current UTC day only: the visitor hash is
-- SHA-256(salt, IP, user agent), so once a day's salt is deleted no stored hash links back to
-- an IP or to another day. crates/worker/js/entry.mjs creates it and deletes older days.
-- stats_daily keeps per-day rollups (written by the nightly run) for ranges older than the
-- Analytics Engine dataset's 3 months; one row per (day, kind, key), so a re-run of a day
-- overwrites its rows instead of adding to them.
--
-- Only new tables; no existing row is read or changed. IF NOT EXISTS makes a re-run a no-op.
-- Rollback: DROP TABLE stats_salt; DROP TABLE stats_daily; a Worker from before names neither.
CREATE TABLE IF NOT EXISTS stats_salt (
  day TEXT PRIMARY KEY,
  salt BLOB NOT NULL
);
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
