-- The outbox of reply notices (docs/architecture/mail.md): when a reply becomes visible (inserted
-- approved, or its first approval, as `comment_events`) and the comment it answers has an active
-- subscription at that instant, a trigger leaves one row here, in the same statement, so no write
-- path can forget it. The cron job mails and deletes the rows. Only while `mail_replies` is true:
-- with the switch off a reply writes nothing (one small settings read, only for replies).
-- Additive (a new table and triggers, nothing the previous release reads).
CREATE TABLE IF NOT EXISTS comment_reply_mail (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  comment_id INTEGER NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TRIGGER IF NOT EXISTS comment_reply_mail_insert AFTER INSERT ON comments
  WHEN NEW.status = 'approved' AND NEW.parent_id IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_replies' AND value_json = 'true')
    AND EXISTS (SELECT 1 FROM comment_subscriptions s
      WHERE s.comment_id = COALESCE(NEW.reply_to_id, NEW.parent_id) AND s.status = 'active')
BEGIN
  INSERT INTO comment_reply_mail (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;

-- `edit_locked` is set by the first approval and never cleared (as `comment_events_update`), so
-- approved -> trashed -> approved again is not announced a second time.
CREATE TRIGGER IF NOT EXISTS comment_reply_mail_update AFTER UPDATE OF status ON comments
  WHEN NEW.status = 'approved' AND OLD.status IS NOT 'approved' AND NEW.parent_id IS NOT NULL
    AND OLD.edit_locked = 0
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_replies' AND value_json = 'true')
    AND EXISTS (SELECT 1 FROM comment_subscriptions s
      WHERE s.comment_id = COALESCE(NEW.reply_to_id, NEW.parent_id) AND s.status = 'active')
BEGIN
  INSERT INTO comment_reply_mail (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;
