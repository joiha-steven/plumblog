-- plumblog schema v34: folder redirects (docs/decisions/2026-12-07-folder-redirects.md).
--
-- `redirect_prefixes`: every missing page under `from_prefix` (`/category/`, always ending in
-- `/`) goes to `to_path`: `/tag/*` keeps the rest of the path (`/category/news` -> `/tag/news`),
-- any other path takes the whole folder there. The reader asks only on a would-be 404 after the
-- exact `redirects` row missed, by primary-key probes of the request's own folders, so the
-- cost does not grow with the rows (at most `plumblog_store::MAX_FOLDER_RULES`).
-- A new table only: no existing row is read or changed, and IF NOT EXISTS makes a second run a
-- no-op. Rollback: DROP TABLE redirect_prefixes.
CREATE TABLE IF NOT EXISTS redirect_prefixes (
  from_prefix TEXT    PRIMARY KEY CHECK (from_prefix LIKE '/%/'),
  to_path     TEXT    NOT NULL,
  created_at  INTEGER NOT NULL
) WITHOUT ROWID;
