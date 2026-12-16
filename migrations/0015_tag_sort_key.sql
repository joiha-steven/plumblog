-- plumblog schema v15: the admin's tag list (GET /api/v1/tags) orders by display name, not
-- slug. Collation (Vietnamese letters and tones, numbers by value) cannot be done in SQL, so
-- the Worker stores a key computed in Rust (plumblog_model::sort_key::tag_sort_key) and keyset
-- pages walk tags_sort_key, one bounded index range per page.
--
-- Existing rows: sort_key is '' for all of them (they sort first) until `blog` writes it right
-- after applying migrations (crates/cli/src/tag_keys.rs: on every run it fixes any key that
-- differs from its name's, batches of 500, each write a compare-and-set on the key read, so a
-- key a Worker wrote meanwhile wins). No row is read, changed or dropped here.
-- Re-running: wrangler and `blog` record applied files and never run one twice; run by hand a
-- second time, the ALTER fails ("duplicate column name") before anything else. Rollback:
-- DROP INDEX tags_sort_key; ALTER TABLE tags DROP COLUMN sort_key; a Worker from before never
-- names the column.
--
-- Cost: one more index entry per tag.
ALTER TABLE tags ADD COLUMN sort_key TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS tags_sort_key ON tags (sort_key, id);
