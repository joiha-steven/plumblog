-- plumblog schema v14: rate limit state in D1 (docs/ARCHITECTURE.md, Rate limits).
-- `upload_usage`: bytes the API stored per UTC day, for the daily upload cap (setting
-- `upload_daily_bytes`). `day` is whole UTC days since 1970-01-01; one row per day with
-- uploads, so it needs no pruning.
-- `log_claims`: one row per caller and minute in which a refusal was written to the system
-- log; the primary key makes `INSERT OR IGNORE` write nothing for a minute already claimed,
-- so a client retrying past a limit logs one row a minute. Claims older than the minute
-- before are deleted with each new claim.
--
-- Existing rows: none touched; both tables are new. Uploads before this migration are not
-- counted, so the first day may take up to one cap more.
-- Re-running: IF NOT EXISTS makes it a no-op.
-- Rollback: DROP TABLE upload_usage; DROP TABLE log_claims; an older Worker never reads them.
CREATE TABLE IF NOT EXISTS upload_usage (
  day INTEGER PRIMARY KEY,
  bytes INTEGER NOT NULL CHECK (bytes >= 0)
);
CREATE TABLE IF NOT EXISTS log_claims (
  key TEXT NOT NULL,
  minute INTEGER NOT NULL,
  PRIMARY KEY (key, minute)
) WITHOUT ROWID;
