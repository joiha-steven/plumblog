-- plumblog schema v36: signed package zips (issue #456; docs/ARCHITECTURE.md, Theme and plugin
-- packages; docs/decisions/2026-12-08-package-zip.md).
--
-- `package_keys`: the author key pinned to a package id by its first signed install. A later
-- zip of that id signed by another key, or not signed at all, is refused, so a stolen or
-- spoofed upload cannot replace a signed theme. `public_key` is the 32-byte Ed25519 key as
-- lowercase hex (what is compared); `key_id` is minisign's 8-byte id as it prints it (shown
-- only: an author picks it). No route removes a row: a new key means a new package id.
-- `packages.signed`: 1 when that version came from a zip signed by the pinned key, else 0
-- (every row so far: the document route takes no signature).
-- A new table and a column with a constant default: no existing row is read or rewritten.
-- ALTER TABLE has no IF NOT EXISTS: like every migration, this file runs once (d1_migrations).
-- Rollback: DROP TABLE package_keys; ALTER TABLE packages DROP COLUMN signed (an older Worker
-- never reads either, so leaving them in place is also safe).
CREATE TABLE IF NOT EXISTS package_keys (
  kind       TEXT    NOT NULL CHECK (kind IN ('theme', 'plugin')),
  id         TEXT    NOT NULL,           -- `<author>/<name>`
  key_id     TEXT    NOT NULL,           -- 16 hex digits
  public_key TEXT    NOT NULL,           -- 64 lowercase hex
  pinned_at  INTEGER NOT NULL,
  PRIMARY KEY (kind, id)
);
ALTER TABLE packages ADD COLUMN signed INTEGER NOT NULL DEFAULT 0 CHECK (signed IN (0, 1));
