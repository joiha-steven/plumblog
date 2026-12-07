-- plumblog schema v32: files over the single upload's cap go up in parts (docs/decisions/2026-12-07-chunked-upload.md).
--
-- `media_uploads`: one R2 multipart upload in progress (or completed, until the cron removes the
-- row a day later). Only its user sees it; deleting the user or the finished item deletes it
-- (the R2 parts of an unfinished one are then left to R2's own 7-day abort rule). `parts` is the
-- ceiling of `bytes / part_bytes`. `day` is the UTC day `bytes` were reserved on
-- (`upload_usage`), so an abort gives back the right day.
-- `media_upload_parts`: the parts stored so far, by number; sending one again replaces it.
-- New tables only: no existing row is read or changed, and IF NOT EXISTS makes a second run a
-- no-op. Rollback: DROP TABLE media_upload_parts; DROP TABLE media_uploads.
CREATE TABLE IF NOT EXISTS media_uploads (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  r2_key       TEXT    NOT NULL UNIQUE,
  r2_upload_id TEXT    NOT NULL,
  mime         TEXT    NOT NULL,                   -- declared, checked against the bytes on completion
  stored_mime  TEXT    NOT NULL,                   -- application/octet-stream for a picture
  name         TEXT    NOT NULL,
  alt          TEXT    NOT NULL DEFAULT '',
  bytes        INTEGER NOT NULL CHECK (bytes > 0),
  part_bytes   INTEGER NOT NULL CHECK (part_bytes > 0),
  parts        INTEGER NOT NULL CHECK (parts = (bytes + part_bytes - 1) / part_bytes),
  day          INTEGER NOT NULL,
  created_at   INTEGER NOT NULL,
  scrubbed     INTEGER NOT NULL DEFAULT 0 CHECK (scrubbed IN (0, 1)), -- the browser removed location (pictures)
  media_id     INTEGER REFERENCES media (id) ON DELETE CASCADE
);
-- The cron's oldest-first scan.
CREATE INDEX IF NOT EXISTS media_uploads_created ON media_uploads (created_at, id);
-- The ON DELETE actions from users and media need these.
CREATE INDEX IF NOT EXISTS media_uploads_user ON media_uploads (user_id);
CREATE INDEX IF NOT EXISTS media_uploads_media ON media_uploads (media_id);

CREATE TABLE IF NOT EXISTS media_upload_parts (
  upload_id INTEGER NOT NULL REFERENCES media_uploads (id) ON DELETE CASCADE,
  n         INTEGER NOT NULL CHECK (n >= 1),
  etag      TEXT    NOT NULL,
  bytes     INTEGER NOT NULL CHECK (bytes >= 0),
  PRIMARY KEY (upload_id, n)
) WITHOUT ROWID;
