-- plumblog schema v30: the `media_clean` token scope (docs/decisions/2026-12-06-clean-existing-media.md):
-- the one-hour token `blog media clean` mints for itself, which reaches only the media-clean routes.
-- SQLite cannot change a CHECK in place, so api_tokens is rebuilt as 0005 did: same columns, same
-- ids (INTEGER PRIMARY KEY = rowid, copied explicitly), same UNIQUE on token_hash, same index.
-- Dropping the table drops its trigger too, so the anonymity trigger of 0027 is created again,
-- word for word.
--
-- Existing rows: every row is copied as is; nothing is dropped until the copy exists.
-- Foreign keys: no table, trigger or view references api_tokens; the new table references users
-- exactly like the old one. Deferred to the end of the transaction, as D1 documents for rebuilds.
-- Re-running: api_tokens_new exists only between CREATE and RENAME of one run, so a second run
-- rebuilds the table again with the same rows and the trigger again (IF NOT EXISTS). Plain CREATE
-- (not IF NOT EXISTS) makes a leftover api_tokens_new fail loudly instead of copying rows twice.
-- Rollback: revoke and delete media_clean tokens (they expire within the hour anyway), then
-- rebuild the same way with the 0005 CHECK ('read', 'writer', 'owner') and the 0027 trigger.

PRAGMA defer_foreign_keys = true;

CREATE TABLE api_tokens_new (
  id         INTEGER PRIMARY KEY,
  user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  name       TEXT    NOT NULL,
  token_hash TEXT    NOT NULL UNIQUE,                   -- every API call: lookup by hash
  scope      TEXT    NOT NULL CHECK (scope IN ('read', 'writer', 'owner', 'media_clean')),
  created_at INTEGER NOT NULL,
  expires_at INTEGER,                                   -- NULL = no expiry
  revoked_at INTEGER                                    -- NULL = active; kept for the audit trail
);

INSERT INTO api_tokens_new (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at)
  SELECT id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at FROM api_tokens;

DROP TABLE api_tokens;
ALTER TABLE api_tokens_new RENAME TO api_tokens;

-- Account page: list a user's tokens; deleting a user cascades through it.
CREATE INDEX api_tokens_user ON api_tokens (user_id);

-- 0027, unchanged: while anonymity mode is on, a revoked token is deleted, not kept.
CREATE TRIGGER IF NOT EXISTS api_tokens_anonymity AFTER UPDATE OF revoked_at ON api_tokens
  WHEN NEW.revoked_at IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  DELETE FROM api_tokens WHERE id = NEW.id;
END;
