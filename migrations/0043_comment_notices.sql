-- Owner notices for pending comments (comments phase C5): each webhook remembers the id of the
-- newest pending comment it has been told about, so a comment is announced once. A webhook
-- starts at the newest waiting comment when it is created or switched on (never 0 for a site
-- with an old backlog), so only comments that arrive after that are announced.
-- A default, not null: the previous release's Worker never reads it (additive, #684).
ALTER TABLE webhooks ADD COLUMN comment_cursor INTEGER NOT NULL DEFAULT 0;
UPDATE webhooks SET comment_cursor = COALESCE((SELECT MAX(id) FROM comments WHERE status = 'pending'), 0);
-- "Pending comments after id N" (the cron's notice read and the gate's EXISTS) reads only the
-- pending rows, however many comments there are. Partial, so approved comments add nothing to it.
CREATE INDEX IF NOT EXISTS comments_pending_id ON comments (id) WHERE status = 'pending';
