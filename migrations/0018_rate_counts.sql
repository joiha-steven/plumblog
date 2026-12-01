-- plumblog schema v18: per-caller write counters in D1 (docs/ARCHITECTURE.md, Rate limits;
-- issue #197). The WRITE_LIMIT binding never refuses on the Free plan, so D1 counts writes
-- too. One row per user (`write:user:<id>`, shared by all their tokens and sessions; the
-- owner's own browser session has `write:user:<id>:session`, minute only):
-- - `n` writes in UTC minute `minute` (ms / 60 000), for the per-minute limit;
-- - `day_rows` D1 rows its writes wrote in UTC day `day` (ms / 86 400 000), for the daily
--   budget (setting `write_daily_rows`).
-- A later minute or day restarts its count, so the table holds one row per caller that ever
-- wrote through the API and needs no pruning job; one upsert counts a write and writes
-- nothing when either limit refuses.
--
-- Existing rows: none touched; the table is new. Writes before this migration are not counted.
-- Re-running: IF NOT EXISTS makes it a no-op.
-- Rollback: DROP TABLE rate_counts; an older Worker never reads it.
CREATE TABLE IF NOT EXISTS rate_counts (
  key TEXT PRIMARY KEY,
  minute INTEGER NOT NULL,
  n INTEGER NOT NULL CHECK (n >= 1),
  day INTEGER NOT NULL,
  day_rows INTEGER NOT NULL CHECK (day_rows >= 0)
) WITHOUT ROWID;
