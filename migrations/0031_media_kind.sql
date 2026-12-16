-- plumblog schema v31: the media library holds files beyond pictures (docs/decisions/2026-12-07-media-files.md).
--
-- `media.kind`: 'picture', 'file' or 'video', written by `create_media` from the mime
-- (`plumblog_model::media_types::kind_of`); every row so far is a picture. A file or video keeps
-- width = height = 1 (this table's CHECKs; rebuilding it to allow NULL is not worth it) and the
-- API answers null for both. The index serves the library's pictures/files filter: SQLite reads
-- only the rows of the kinds asked for, so a few files in a large library cost a few reads.
ALTER TABLE media ADD COLUMN kind TEXT NOT NULL DEFAULT 'picture' CHECK (kind IN ('picture', 'file', 'video'));
CREATE INDEX media_kind_created ON media (kind, created_at, id);
