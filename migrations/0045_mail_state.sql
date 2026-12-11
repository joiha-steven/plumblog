-- Owner mail digests (comments phase C6): where the digest of comments waiting for review stands.
-- One row. `comment_cursor` is the newest pending comment id already mailed (so a comment is
-- mailed once); `next_at_ms` is the earliest the next mail may go (the digest spacing, or the
-- backoff after a failed send); `failures` and `last_error` (a stable code, never a message with
-- an address) feed the admin's note. Kept apart from `settings` because every settings write
-- bumps the content version and empties the page cache; a mail must not.
-- No row until the owner switches the digest on (`mail_start` writes it), so a new table starts empty.
-- A new table: the previous release's Worker never reads it (additive, #684).
CREATE TABLE IF NOT EXISTS mail_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  comment_cursor INTEGER NOT NULL DEFAULT 0,
  next_at_ms INTEGER NOT NULL DEFAULT 0,
  last_sent_ms INTEGER NOT NULL DEFAULT 0,
  failures INTEGER NOT NULL DEFAULT 0,
  last_error TEXT
);
