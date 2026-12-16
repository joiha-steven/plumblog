-- plumblog schema v55: the bundled `lightbox` plugin (a click on a post's photo opens it full
-- size; docs/decisions/2026-12-16-lightbox.md) starts on, for new sites and for sites
-- upgrading to it, as `embeds` does (0051). Bundled plugins are off until a row says otherwise,
-- so this adds the one row. `OR IGNORE`: a row already there (an owner's choice, a site
-- restored with it, this file run again) is never changed. The `version_plugins_insert`
-- trigger bumps the content version, so cached pages are rendered again with the plugin.
-- Rollback: the owner turns it off in Settings (the row stays, off); or
-- DELETE FROM plugins WHERE id = 'lightbox' to fall back to "off until turned on".
INSERT OR IGNORE INTO plugins (id, enabled, disabled_reason, updated_at)
  VALUES ('lightbox', 1, NULL, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER));
