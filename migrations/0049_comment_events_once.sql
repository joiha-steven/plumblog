-- A comment is announced to webhooks once (fixes a hole in 0046): the update trigger relied on
-- `edit_locked`, which a comment stored already approved (a trusted browser, the owner) never gets
-- on purpose (its author may still edit it), so approved -> trashed -> approved again queued a
-- second `comment.approved`. `comment_events_seen` remembers the comment itself, written in the
-- same statement as the outbox row; the triggers skip a comment that is in it. Every comment
-- approved before this file goes in it too (one insert-select; idempotent), so a trusted
-- browser's older comment is not announced once more when it is trashed and approved again.
-- Additive: a new table; the two triggers are dropped and made again under the same names.
CREATE TABLE IF NOT EXISTS comment_events_seen (
  comment_id INTEGER PRIMARY KEY REFERENCES comments(id) ON DELETE CASCADE
);

INSERT OR IGNORE INTO comment_events_seen (comment_id) SELECT id FROM comments WHERE status = 'approved';

DROP TRIGGER IF EXISTS comment_events_insert;
CREATE TRIGGER comment_events_insert AFTER INSERT ON comments
  WHEN NEW.status = 'approved'
    AND EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1
      AND ((',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.approved,%'
        OR (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.replied,%'))
BEGIN
  INSERT OR IGNORE INTO comment_events_seen (comment_id) VALUES (NEW.id);
  INSERT INTO comment_events (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;

DROP TRIGGER IF EXISTS comment_events_update;
CREATE TRIGGER comment_events_update AFTER UPDATE OF status ON comments
  WHEN NEW.status = 'approved' AND OLD.status IS NOT 'approved'
    AND OLD.edit_locked = 0
    AND NOT EXISTS (SELECT 1 FROM comment_events_seen WHERE comment_id = NEW.id)
    AND EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1
      AND ((',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.approved,%'
        OR (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.replied,%'))
BEGIN
  INSERT OR IGNORE INTO comment_events_seen (comment_id) VALUES (NEW.id);
  INSERT INTO comment_events (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;
