-- plumblog schema v11: bytes the API stored per UTC day, for the daily upload cap
-- (setting `upload_daily_bytes`, docs/ARCHITECTURE.md, Rate limits). `day` is whole UTC days
-- since 1970-01-01. One row per day with uploads, so it needs no pruning.
--
-- Existing rows: none touched; the table is new. Uploads before this migration are not
-- counted, so the first day may take up to one cap more.
-- Re-running: IF NOT EXISTS makes it a no-op.
-- Rollback: DROP TABLE upload_usage; an older Worker never reads it.
CREATE TABLE IF NOT EXISTS upload_usage (
  day INTEGER PRIMARY KEY,
  bytes INTEGER NOT NULL CHECK (bytes >= 0)
);
