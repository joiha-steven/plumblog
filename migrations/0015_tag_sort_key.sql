-- plumblog schema v15: the admin's tag list (GET /api/v1/tags) orders by display name, not
-- slug. Collation (Vietnamese letters and tones, numbers by value) cannot be done in SQL, so
-- the Worker stores a key computed in Rust (plumblog_model::sort_key::tag_sort_key) and keyset
-- pages walk tags_sort_key, one bounded index range per page.
--
-- Existing rows: sort_key is '' for all of them (they sort first) until `blog` fills it in
-- right after applying migrations (batches of 500, each write guarded by sort_key = '', so a
-- key a newer Worker wrote is never overwritten). No row is read, changed or dropped here.
-- Re-running: wrangler and `blog` record applied files and never run one twice; run by hand a
-- second time, the ALTER fails ("duplicate column name") before anything else. Rollback:
-- DROP INDEX tags_sort_key; ALTER TABLE tags DROP COLUMN sort_key; a Worker from before never
-- names the column.
--
-- Cost: one more index entry per tag.
ALTER TABLE tags ADD COLUMN sort_key TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS tags_sort_key ON tags (sort_key, id);
