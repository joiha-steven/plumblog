-- plumblog schema v35: keys the Worker makes for itself (docs/decisions/2026-12-08-first-run-setup.md).
--
-- `generated_keys`: a site installed with the Deploy to Cloudflare button has no `blog setup`
-- to put the WEBHOOK_KEY and LIMIT_KEY Worker secrets, so the Worker makes each on first need
-- (insert-if-absent, then read back by primary key) and reads it from here while the secret is
-- missing. With the secret set, no row is made or read. No route, MCP tool, export or backup
-- reads this table; `blog deploy` turns each row into the real secret and deletes it.
-- A new table only: no existing row is read or changed, and IF NOT EXISTS makes a second run a
-- no-op. Rollback: DROP TABLE generated_keys (after `blog deploy` has moved any row, or the
-- sealed webhook secrets and the limiter counts made with them are lost).
CREATE TABLE IF NOT EXISTS generated_keys (
  name       TEXT    PRIMARY KEY CHECK (name IN ('WEBHOOK_KEY', 'LIMIT_KEY')),
  value      TEXT    NOT NULL CHECK (length(value) > 0),
  created_at INTEGER NOT NULL
) WITHOUT ROWID;
