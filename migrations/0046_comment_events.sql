-- Comment events for webhooks (comments phase C7): `comment.approved` and `comment.replied`.
-- A comment becoming visible (a moderator's approval, a trusted browser's own comment, an
-- approval that trusts a browser and lets its other comments through) leaves one row here, in
-- the same statement, so no write path can forget it. The cron turns rows into deliveries
-- (crates/worker/src/webhooks/comment_events.rs) and deletes them in the same batch.
-- Only while a webhook listens: with none enabled for these events a trigger writes nothing,
-- so a site that does not use them pays one small read of the webhooks table per approval.
-- Additive (a new table and triggers, nothing the previous release reads).
CREATE TABLE IF NOT EXISTS comment_events (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  comment_id INTEGER NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TRIGGER IF NOT EXISTS comment_events_insert AFTER INSERT ON comments
  WHEN NEW.status = 'approved'
    AND EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1
      AND ((',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.approved,%'
        OR (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.replied,%'))
BEGIN
  INSERT INTO comment_events (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;

-- `edit_locked` is set by the first approval (insert as approved, or the status update) and never
-- cleared, so approved -> trashed or spam -> approved again is not announced a second time.
CREATE TRIGGER IF NOT EXISTS comment_events_update AFTER UPDATE OF status ON comments
  WHEN NEW.status = 'approved' AND OLD.status IS NOT 'approved'
    AND OLD.edit_locked = 0
    AND EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1
      AND ((',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.approved,%'
        OR (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.replied,%'))
BEGIN
  INSERT INTO comment_events (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;
