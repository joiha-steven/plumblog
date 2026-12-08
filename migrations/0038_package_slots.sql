-- plumblog schema v38: one active and one previous row per plugin id (issue #456 step D;
-- docs/ARCHITECTURE.md, Theme and plugin packages; docs/decisions/2026-12-09-plugin-install.md).
--
-- 0033's partial unique indexes allowed one 'active' and one 'previous' row per kind, which
-- left room for a single active plugin. They are recreated keyed by kind and, for plugins,
-- the package id: themes keep exactly their old rule (the key is '' for every theme), and each
-- plugin id gets its own active and previous slot, so several plugins can be active at once.
-- Drops and recreates two indexes over `packages` (a handful of rows on any site): no row is
-- read into another table or rewritten. Running it again is a no-op (IF EXISTS / IF NOT EXISTS).
-- Rollback: drop the two indexes and run 0033's two CREATE INDEX lines again (that fails while
-- two plugins are active: deactivate all but one first).
DROP INDEX IF EXISTS packages_one_active;
DROP INDEX IF EXISTS packages_one_previous;
CREATE UNIQUE INDEX IF NOT EXISTS packages_one_active
  ON packages (kind, CASE WHEN kind = 'theme' THEN '' ELSE id END) WHERE status = 'active';
CREATE UNIQUE INDEX IF NOT EXISTS packages_one_previous
  ON packages (kind, CASE WHEN kind = 'theme' THEN '' ELSE id END) WHERE status = 'previous';
