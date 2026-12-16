-- The outbox of reply notices (docs/architecture/mail.md): when a reply becomes visible (inserted
-- approved, or approved from another status) and the comment it answers has an active
-- subscription at that instant, a trigger leaves one row here, in the same statement, so no write
-- path can forget it. The cron job mails the rows and keeps them: `comment_id` is UNIQUE and the
-- triggers skip a comment that already has a row, so approved -> trashed -> approved never mails
-- twice (a reply stored already approved never sets `edit_locked`, so that flag cannot tell).
-- `state`: queued, then sent, skipped (nobody to mail, or throttled) or failed (attempts used up).
-- `attempts` counts claims (3 at most); `sub_id` and `done_at` (ms) record who was mailed and
-- when, for the daily cap and the one-notice-an-hour-per-subscription throttle. Only while
-- `mail_replies` is true. Additive (a new table and triggers, nothing the previous release reads).
CREATE TABLE IF NOT EXISTS comment_reply_mail (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  comment_id INTEGER NOT NULL UNIQUE REFERENCES comments(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  state      TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'sent', 'skipped', 'failed')),
  attempts   INTEGER NOT NULL DEFAULT 0,
  sub_id     INTEGER,
  done_at    INTEGER
);

-- What waits (the job and the cron gate read only this), what went out today, and what one
-- subscription got lately: all partial, so an idle site reads nothing.
CREATE INDEX IF NOT EXISTS comment_reply_mail_queued ON comment_reply_mail (id) WHERE state = 'queued';
CREATE INDEX IF NOT EXISTS comment_reply_mail_sent ON comment_reply_mail (done_at) WHERE state = 'sent';
CREATE INDEX IF NOT EXISTS comment_reply_mail_sub ON comment_reply_mail (sub_id, done_at) WHERE state = 'sent';

CREATE TRIGGER IF NOT EXISTS comment_reply_mail_insert AFTER INSERT ON comments
  WHEN NEW.status = 'approved' AND NEW.parent_id IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_replies' AND value_json = 'true')
    AND EXISTS (SELECT 1 FROM comment_subscriptions s
      WHERE s.comment_id = COALESCE(NEW.reply_to_id, NEW.parent_id) AND s.status = 'active')
BEGIN
  INSERT OR IGNORE INTO comment_reply_mail (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;

CREATE TRIGGER IF NOT EXISTS comment_reply_mail_update AFTER UPDATE OF status ON comments
  WHEN NEW.status = 'approved' AND OLD.status IS NOT 'approved' AND NEW.parent_id IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_replies' AND value_json = 'true')
    AND EXISTS (SELECT 1 FROM comment_subscriptions s
      WHERE s.comment_id = COALESCE(NEW.reply_to_id, NEW.parent_id) AND s.status = 'active')
BEGIN
  INSERT OR IGNORE INTO comment_reply_mail (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;
