-- Trusted browsers and replies (docs/decisions/2026-12-09-comments-module.md, issue #621 C2).
-- A commenter is a browser, not a person: the cookie holds a random key, only its SHA-256
-- (hex) is stored. `status`: 'new' (comments wait for moderation), 'trusted' (post at once,
-- set when one of their comments is approved or by the owner), 'blocked' (stored as spam).
CREATE TABLE commenters (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  key_hash   TEXT    NOT NULL UNIQUE,
  name       TEXT    NOT NULL,
  status     TEXT    NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'trusted', 'blocked')),
  created_at INTEGER NOT NULL
);

-- Existing comments keep every column; the new ones are NULL (no commenter, not an author
-- reply, not a reply to a specific comment, never edited). `parent_id` stays the thread root;
-- `reply_to_id` is the comment actually answered (a reply to a reply stores the root as
-- `parent_id`). Nothing is backfilled: no existing row is written.
ALTER TABLE comments ADD COLUMN commenter_id INTEGER REFERENCES commenters (id) ON DELETE SET NULL;
ALTER TABLE comments ADD COLUMN author_user_id INTEGER REFERENCES users (id) ON DELETE SET NULL;
ALTER TABLE comments ADD COLUMN reply_to_id INTEGER REFERENCES comments (id) ON DELETE SET NULL;
ALTER TABLE comments ADD COLUMN edited_at INTEGER;
-- 1 once a moderator approved the comment from any other status (pending, spam, trashed): its author may not edit it
-- after that (approving made the browser trusted; an edit would reach the page unseen). A
-- comment a trusted browser posted straight to the page is never locked. Written by the same
-- UPDATE that sets the status, so there is no window between the two.
ALTER TABLE comments ADD COLUMN edit_locked INTEGER NOT NULL DEFAULT 0;

-- Each serves the foreign key action of its column (a parent delete finds its children by
-- index, not by scanning comments). Partial: a comment without the column writes no index row,
-- so a plain reader comment costs one extra row written (commenter_id), not three.
CREATE INDEX comments_commenter ON comments (commenter_id) WHERE commenter_id IS NOT NULL;
CREATE INDEX comments_author_user ON comments (author_user_id) WHERE author_user_id IS NOT NULL;
CREATE INDEX comments_reply_to ON comments (reply_to_id) WHERE reply_to_id IS NOT NULL;

-- The new columns readers can see (author badge, answered comment, "edited") must bump the page
-- version like the others: the update trigger is recreated with them
-- (crates/worker/src/d1/version_rules.rs; `print_version_triggers` prints it). `commenter_id`
-- is not watched. Dropping and creating a trigger writes no row.
DROP TRIGGER IF EXISTS version_comments_update;

CREATE TRIGGER version_comments_update AFTER UPDATE OF post_id, parent_id, author_name, body, body_html, status, author_user_id, reply_to_id, edited_at
  ON comments
  WHEN (OLD.status = 'approved' OR NEW.status = 'approved')
    AND (OLD.post_id IS NOT NEW.post_id OR OLD.parent_id IS NOT NEW.parent_id OR OLD.author_name IS NOT NEW.author_name OR OLD.body IS NOT NEW.body OR OLD.body_html IS NOT NEW.body_html OR OLD.status IS NOT NEW.status OR OLD.author_user_id IS NOT NEW.author_user_id OR OLD.reply_to_id IS NOT NEW.reply_to_id OR OLD.edited_at IS NOT NEW.edited_at)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
