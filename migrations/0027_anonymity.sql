-- plumblog schema v27: anonymity mode (docs/decisions/2026-12-05-anonymity-mode.md). While the
-- setting `anonymity` is the JSON `true`, no revoked token, used invite, passkey name or passkey
-- last-used time stays stored, whichever statement wrote it: revoking (one token, a disabled or
-- demoted user, a password change, an owner reset), accepting an invite, adding a passkey or
-- signing in with one. Triggers rather than code at each of those writes, so a write added later
-- cannot forget the rule. Each reads the one settings row by its primary key. The site time zone
-- is refused while the mode is on, whoever writes it (the API, `blog`'s direct D1 writes): the
-- abort message is the error code the Worker answers with.
--
-- Existing rows: untouched; turning the mode on runs the sweep that clears them.
-- Re-running: IF NOT EXISTS, so a second run changes nothing.
-- Rollback: DROP TRIGGER the six names below; nothing else changes.

CREATE TRIGGER IF NOT EXISTS api_tokens_anonymity AFTER UPDATE OF revoked_at ON api_tokens
  WHEN NEW.revoked_at IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  DELETE FROM api_tokens WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS invites_anonymity AFTER UPDATE OF used_at ON invites
  WHEN NEW.used_at IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  DELETE FROM invites WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS passkeys_anonymity_insert AFTER INSERT ON passkeys
  WHEN (NEW.name <> '' OR NEW.last_used_at IS NOT NULL)
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  UPDATE passkeys SET name = '', last_used_at = NULL WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS passkeys_anonymity_update AFTER UPDATE OF name, last_used_at ON passkeys
  WHEN (NEW.name <> '' OR NEW.last_used_at IS NOT NULL)
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  UPDATE passkeys SET name = '', last_used_at = NULL WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS settings_zone_anonymity_insert BEFORE INSERT ON settings
  WHEN NEW.key = 'site_timezone'
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  SELECT RAISE(ABORT, 'settings.anonymity_on');
END;

CREATE TRIGGER IF NOT EXISTS settings_zone_anonymity_update BEFORE UPDATE ON settings
  WHEN NEW.key = 'site_timezone'
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  SELECT RAISE(ABORT, 'settings.anonymity_on');
END;
