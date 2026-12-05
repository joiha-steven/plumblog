-- plumblog schema v29: cleaning existing media for anonymity mode (docs/ARCHITECTURE.md, Anonymity
-- mode, "Cleaning existing media").
--
-- `media_trash`: the R2 keys a clean's commit moved an item off. The commit records them in the
-- same D1 batch that points the row at the cleaned copies, then deletes the objects and the rows;
-- a key whose delete failed (or was cut off) stays, and `POST /api/v1/media/clean/trash` (or the
-- same commit sent again, for its own item) deletes it later. Nothing else is ever deleted from R2
-- by those routes, so a live original can never be listed here.
--
-- `media.clean_run`: a random value each commit writes in its first statement; every later
-- statement of that batch (and of its undo) runs only while the row holds it, so a commit that
-- lost to another, even one with the same body, changes nothing.
--
-- Existing rows: none in the new table; `clean_run` is NULL on every media row until a commit.
-- Re-running: the migration table applies it once; run again by hand, the table is skipped
-- (IF NOT EXISTS) and the ALTER fails on the existing column, changing nothing.
-- Rollback: DROP TABLE media_trash; ALTER TABLE media DROP COLUMN clean_run (list any keys still
-- in media_trash first: they stay in R2 unreferenced). A Worker from before names neither.

CREATE TABLE IF NOT EXISTS media_trash (
  key      TEXT    PRIMARY KEY,                         -- R2 key to delete
  media_id INTEGER NOT NULL,                            -- the item it belonged to (no FK: kept if the item goes)
  at       INTEGER NOT NULL                             -- ms, when the commit recorded it
) WITHOUT ROWID;

ALTER TABLE media ADD COLUMN clean_run TEXT;
