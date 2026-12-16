-- Reader reply subscriptions (#621 phase 3, docs/architecture/mail.md): a commenter who ticks
-- "Email me about replies" leaves one row per comment. `pending` until the reader confirms by
-- the mailed link (double opt-in), then `active`; unsubscribing deletes the row, and so does
-- deleting the comment (cascade). `confirm_sent_at` (ms) is set when the confirmation mail is
-- claimed, NULL before; `covered` is 1 for a row that took another row's mail time (24-hour rule). Unconfirmed rows are deleted after 7 days. The address lives only here:
-- never on a page, in an export or in a log (`version_rules`: hidden); `blog backup` keeps it.
-- A new table: the previous release's Worker never reads it (additive, #684).
CREATE TABLE IF NOT EXISTS comment_subscriptions (
  id              INTEGER PRIMARY KEY,
  comment_id      INTEGER NOT NULL UNIQUE REFERENCES comments(id) ON DELETE CASCADE,
  email           TEXT NOT NULL,
  status          TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'active')),
  confirm_sent_at INTEGER,
  covered         INTEGER NOT NULL DEFAULT 0,
  created_at      INTEGER NOT NULL
);

-- The job's next confirmations to send, oldest first; empty when nothing waits.
CREATE INDEX IF NOT EXISTS comment_subscriptions_unsent ON comment_subscriptions (id)
  WHERE status = 'pending' AND confirm_sent_at IS NULL;

-- Unconfirmed rows by age, for the 7-day expiry (and the off switch's delete).
CREATE INDEX IF NOT EXISTS comment_subscriptions_pending_age ON comment_subscriptions (created_at)
  WHERE status = 'pending';

-- Confirmations sent to an address, for the one-mail-per-address-per-24h rule.
CREATE INDEX IF NOT EXISTS comment_subscriptions_sent_email
  ON comment_subscriptions (email, confirm_sent_at)
  WHERE confirm_sent_at IS NOT NULL;

-- Every row of one address: a new row is active at once when the address already confirmed one,
-- one confirm link confirms all its pending rows, and unsubscribing removes them all.
CREATE INDEX IF NOT EXISTS comment_subscriptions_email ON comment_subscriptions (email);

-- A comment sent to spam or the trash, by any path (moderation, the reader's own delete, a
-- blocked browser's bulk move), takes its subscription with it: no address is kept for, and no
-- mail goes out about, a comment the site does not show. One indexed delete per such change.
CREATE TRIGGER IF NOT EXISTS comment_subscriptions_hidden AFTER UPDATE OF status ON comments
  WHEN NEW.status IN ('spam', 'trashed') AND OLD.status IS NOT NEW.status
BEGIN
  DELETE FROM comment_subscriptions WHERE comment_id = NEW.id;
END;

-- A pending row that SENT a confirmation (covered = 0) may have covered others of its address
-- (the 24-hour rule gives them its time, so their link is its link). When it goes by any path
-- (trash, the reader's delete, the off switch, expiry), those rows are unsent again: the next
-- job run mails them a link of their own. A covered row going changes nothing.
CREATE TRIGGER IF NOT EXISTS comment_subscriptions_uncover AFTER DELETE ON comment_subscriptions
  WHEN OLD.status = 'pending' AND OLD.confirm_sent_at IS NOT NULL AND OLD.covered = 0
BEGIN
  UPDATE comment_subscriptions SET confirm_sent_at = NULL, covered = 0
    WHERE email = OLD.email AND status = 'pending' AND confirm_sent_at = OLD.confirm_sent_at;
END;
