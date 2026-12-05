-- plumblog schema v27: anonymity mode (docs/decisions/2026-12-05-anonymity-mode.md). While the
-- setting `anonymity` is the JSON `true`, no revoked token, used invite, passkey name or passkey
-- last-used time stays stored, whichever statement wrote it: revoking (one token, a disabled or
-- demoted user, a password change, an owner reset), accepting an invite, adding a passkey or
-- signing in with one. Triggers rather than code at each of those writes, so a write added later
-- cannot forget the rule. Each reads the one settings row by its primary key.
--
-- Existing rows: untouched; turning the mode on runs the sweep that clears them.
-- Re-running: IF NOT EXISTS, so a second run changes nothing.
-- Rollback: DROP TRIGGER the four names below; nothing else changes.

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
