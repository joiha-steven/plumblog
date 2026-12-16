-- plumblog schema v33: themes installed into R2 and made active without a deploy (issue #456;
-- docs/ARCHITECTURE.md, Theme and plugin packages).
--
-- `site.theme_package`: the active installed theme as `<author>/<name>@<version>#<hash16>`, or
-- NULL (no installed theme: the pushed theme or the embedded default renders, as before).
-- `packages`: one row per installed version. Its document and files are in R2 under
-- `packages/` (plumblog_model::package_store). At most one 'active' and one 'previous' per
-- kind (the two partial unique indexes); activation moves them in one batch with the site row.
-- Adds a NULL column (no row is rewritten) and a new table: no existing row is read or changed.
-- ALTER TABLE has no IF NOT EXISTS: like every migration, this file runs once (d1_migrations).
-- Rollback: DROP TABLE packages; ALTER TABLE site DROP COLUMN theme_package (an older Worker
-- never reads either, so leaving them in place is also safe).
ALTER TABLE site ADD COLUMN theme_package TEXT;
CREATE TABLE IF NOT EXISTS packages (
  kind         TEXT    NOT NULL CHECK (kind IN ('theme', 'plugin')),
  id           TEXT    NOT NULL,           -- `<author>/<name>`
  version      TEXT    NOT NULL,           -- semver
  hash         TEXT    NOT NULL,           -- SHA-256 hex of the document's content
  status       TEXT    NOT NULL CHECK (status IN ('active', 'previous', 'installed')),
  installed_at INTEGER NOT NULL,
  PRIMARY KEY (kind, id, version)
);
CREATE UNIQUE INDEX IF NOT EXISTS packages_one_active ON packages (kind) WHERE status = 'active';
CREATE UNIQUE INDEX IF NOT EXISTS packages_one_previous ON packages (kind) WHERE status = 'previous';
