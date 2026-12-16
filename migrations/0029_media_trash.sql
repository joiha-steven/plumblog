-- plumblog schema v29: cleaning existing media for anonymity mode (docs/ARCHITECTURE.md, Anonymity
-- mode, "Cleaning existing media").
--
-- `media_trash`: the R2 keys a clean's commit moved an item off. The commit records them in the
-- same D1 batch that points the row at the cleaned copies and deletes nothing;
-- `POST /api/v1/media/clean/trash` deletes the objects and the rows later, never a key a row names
-- and never while a file the item uses now is missing.
--
-- `media.clean_run`: a random value each commit writes in its first statement; every later
-- statement of that batch (and of its undo) runs only while the row holds it, so a commit that
-- lost to another, even one with the same body, changes nothing.
--
-- `media.stripped`: 1 once every file the row names was stripped of all metadata by this server
-- (`image_strip::Mode::All`): an upload while anonymity mode is on sets it in its insert, a clean
-- commit in its row update (its undo puts the old value back), and a size added while the mode
-- is off sets it back to 0. Only the server writes it: "already clean" is never guessed from a
-- file name, since a false yes would leave GPS in an old photo with no warning.
--
-- `media_uploader_sha256` becomes UNIQUE (uploaded_by, sha256, stripped). Upload dedupe with the
-- mode on answers only a stripped row; bytes with nothing to strip keep their hash when
-- stripped, so the stripped copy and the row stored while off share (uploader, sha256). With
-- `stripped` in the key both keep their real hash and a retry dedupes to its own row instead of
-- storing another copy. A row that loses the mark (a size added while off) drops its hash.
-- Same name, so the lookup and its plan tests keep naming it. Building it never fails on
-- existing rows: unique on (uploaded_by, sha256) is unique on any wider key.
--
-- Existing rows: none in the new table; `clean_run` is NULL and `stripped` 0 on every media row;
-- no row's values change when the index is rebuilt.
-- No backfill: nothing on record proves an old file was stripped, uploads made under the mode
-- included, so they are cleaned again (a redundant copy, harmless).
-- Re-running: the migration table applies it once; run again by hand, the table is skipped
-- (IF NOT EXISTS) and the first ALTER fails on the existing column before the index statements,
-- changing nothing.
-- Rollback: UPDATE media SET sha256 = NULL WHERE stripped = 1 AND EXISTS (SELECT 1 FROM media t
-- WHERE t.uploaded_by = media.uploaded_by AND t.sha256 = media.sha256 AND t.stripped = 0);
-- DROP INDEX media_uploader_sha256; CREATE UNIQUE INDEX media_uploader_sha256 ON media
-- (uploaded_by, sha256); DROP TABLE media_trash; ALTER TABLE media DROP COLUMN stripped; ALTER
-- TABLE media DROP COLUMN clean_run (list any keys still in media_trash first: they stay in R2
-- unreferenced). A Worker from before names none of them.

CREATE TABLE IF NOT EXISTS media_trash (
  key      TEXT    PRIMARY KEY,                         -- R2 key to delete
  media_id INTEGER NOT NULL,                            -- the item it belonged to (no FK: kept if the item goes)
  at       INTEGER NOT NULL                             -- ms, when the commit recorded it
) WITHOUT ROWID;

ALTER TABLE media ADD COLUMN clean_run TEXT;
ALTER TABLE media ADD COLUMN stripped INTEGER NOT NULL DEFAULT 0;   -- 0/1, see above

DROP INDEX IF EXISTS media_uploader_sha256;
CREATE UNIQUE INDEX IF NOT EXISTS media_uploader_sha256 ON media (uploaded_by, sha256, stripped);
