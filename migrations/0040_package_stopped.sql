-- plumblog schema v40: remember which plugin version was stopped (issue #456 step D;
-- docs/ARCHITECTURE.md, Theme and plugin packages; docs/decisions/2026-12-09-plugin-stop-keeps-previous.md).
--
-- `packages.stopped` is 1 on the plugin version that was active when the owner stopped using
-- the plugin, 0 everywhere else (themes always 0). Activating another version of that plugin
-- makes the stopped one `previous`, so a roll-back goes to the version that last ran. At most
-- one stopped row per plugin id, and only while none of that id is active (the activation
-- batch clears the flag). The partial index holds the first rule.
-- Adds a column with a constant default (no row is rewritten) and an index over the rows with
-- the flag set (none yet). ALTER TABLE has no IF NOT EXISTS: like every migration, this file
-- runs once (d1_migrations); the index line alone may run again.
-- Rollback: DROP INDEX packages_one_stopped; ALTER TABLE packages DROP COLUMN stopped (an older
-- Worker never reads it, so leaving both in place is also safe).
ALTER TABLE packages ADD COLUMN stopped INTEGER NOT NULL DEFAULT 0 CHECK (stopped IN (0, 1));
CREATE UNIQUE INDEX IF NOT EXISTS packages_one_stopped ON packages (kind, id) WHERE stopped = 1;
