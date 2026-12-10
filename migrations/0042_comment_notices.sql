-- Owner notices for pending comments (comments phase C5): each webhook remembers the id of the
-- newest pending comment it has been told about, so a comment is announced once. 0 = none yet,
-- which sends a webhook that has just subscribed one notice for the comments already waiting.
-- A default, not null: the previous release's Worker never reads it (additive, #684).
ALTER TABLE webhooks ADD COLUMN comment_cursor INTEGER NOT NULL DEFAULT 0;
-- "Pending comments after id N" (the cron's notice read and the gate's EXISTS) reads only the
-- pending rows, however many comments there are. Partial, so approved comments add nothing to it.
CREATE INDEX IF NOT EXISTS comments_pending_id ON comments (id) WHERE status = 'pending';
