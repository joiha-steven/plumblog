-- The weekly backup plugin keeps its job state in the internal setting `weekly_backup`
-- (docs/decisions/2026-12-10-weekly-backup.md). It changes on every cron run while a backup is
-- made and no reader page shows it, so the content-version triggers on `settings` skip it like
-- the other internal keys (crates/worker/src/d1/version_rules.rs `hidden_settings`). Dropped and
-- made again under the same names: only the skipped key list grows. Writes no rows.

DROP TRIGGER IF EXISTS version_settings_insert;
DROP TRIGGER IF EXISTS version_settings_update;
DROP TRIGGER IF EXISTS version_settings_delete;

CREATE TRIGGER IF NOT EXISTS version_settings_insert AFTER INSERT ON settings
  WHEN (NEW.key NOT IN ('setup_code_hash', 'setup_code_expires_at', 'last_backup', 'owner_reset_hash', 'owner_reset_user', 'owner_reset_expires_at', 'owner_reset_at', 'owner_reset_keep_tokens', 'device_key', 'limit_key_epoch', 'update_probe', 'weekly_backup', 'site_id'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;

CREATE TRIGGER IF NOT EXISTS version_settings_update AFTER UPDATE OF key, value_json
  ON settings
  WHEN (NEW.key NOT IN ('setup_code_hash', 'setup_code_expires_at', 'last_backup', 'owner_reset_hash', 'owner_reset_user', 'owner_reset_expires_at', 'owner_reset_at', 'owner_reset_keep_tokens', 'device_key', 'limit_key_epoch', 'update_probe', 'weekly_backup', 'site_id') OR OLD.key NOT IN ('setup_code_hash', 'setup_code_expires_at', 'last_backup', 'owner_reset_hash', 'owner_reset_user', 'owner_reset_expires_at', 'owner_reset_at', 'owner_reset_keep_tokens', 'device_key', 'limit_key_epoch', 'update_probe', 'weekly_backup', 'site_id'))
    AND (OLD.key IS NOT NEW.key OR OLD.value_json IS NOT NEW.value_json)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;

CREATE TRIGGER IF NOT EXISTS version_settings_delete BEFORE DELETE ON settings
  WHEN (OLD.key NOT IN ('setup_code_hash', 'setup_code_expires_at', 'last_backup', 'owner_reset_hash', 'owner_reset_user', 'owner_reset_expires_at', 'owner_reset_at', 'owner_reset_keep_tokens', 'device_key', 'limit_key_epoch', 'update_probe', 'weekly_backup', 'site_id'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
