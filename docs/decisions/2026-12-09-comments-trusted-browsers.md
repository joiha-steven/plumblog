# Trusted browsers, replies and the edit window (issue #621, phase C2)

Context: C1 put comments in one module. C2 adds the data and the Worker rules for three things the
owner chose on 2026-12-09: a reader's browser is trusted after one approved comment, replies go
one level deep, and an author may fix or take back a comment for 15 minutes.

- **A commenter is a browser, not a person.** The first accepted post sets `__Host-pb_commenter`
  (random 32 bytes, 64 hex characters). Only its SHA-256 is stored (`commenters.key_hash`, unique);
  a database dump cannot be turned back into cookies. `__Host-` makes browsers refuse the cookie
  unless it is `Secure`, `Path=/` and has no `Domain`, so a sibling subdomain cannot plant one.
  Malformed cookie values are ignored before any D1 read.
- **Status.** `new` waits for moderation; approving one of its comments (`moderate`) turns it
  `trusted`, and its later comments show at once; `blocked` is stored as `spam` and answered
  exactly like a pending comment, so a spammer learns nothing. The owner's block/trust screen is C4.
- **Replies.** `comments.parent_id` stays the thread root, `reply_to_id` is the comment answered,
  so a reply to a reply shows under the same root and says whom it answers. Only approved comments
  of the same post can be answered (`comments.form_invalid` otherwise).
- **Edit window.** 15 minutes from `created_at` (never `edited_at`, so edits cannot extend it). The
  key hash must be the comment's `commenter_id`, and the comment must be `pending` or `approved`
  (spam and trashed are the moderator's). Edit keeps the status; an approved comment stays
  approved and bumps the page version. Delete is a soft trash, never a cascade, so replies stay.
  A comment that goes from any non-approved status (pending, spam, trashed) to approved is closed to its author for good
  (`comments.edit_locked`, set by the same UPDATE that sets the status): approving the first
  comment makes the browser trusted, and without this the author could swap the approved text
  inside the window and have it shown at once, unmoderated. Comments a trusted browser posts
  straight to the page keep the normal window.
  Refusals reuse `auth.forbidden` (not yours, no key) and `comments.closed` (window over); the
  readable messages are C3's.
- **Judged before written.** A reply target (and its thread root, which must be shown too) is
  checked before the commenter row is created, so a refused post leaves nothing behind; the
  key cookie is still set on a refusal, so a retry is the same browser. Unknown `action=` values
  are refused. Edit and delete act only through the URL of the comment's own post.
- **One route.** Edit, delete and forget post to the comment form's own URL with `action=`, so the
  route table is unchanged and a new comment or reply passes Turnstile and the per-address gate.
  Edit and delete (C3a) carry no Turnstile token: the key is an HttpOnly `__Host-` SameSite cookie
  bound to that browser's own comments, so a bot gains nothing it did not already pass
  Turnstile for, and the widget would only add friction and weight to a small form. Because
  `SameSite=Lax` still sends the cookie from a sibling subdomain, all three also refuse unless
  `Origin` is the site's origin (or, with no `Origin`, `Sec-Fetch-Site: same-origin`). Edit and
  delete first check, with two reads and no write, that the key is a browser that wrote that
  comment, and only then pass the per-address limiter: a junk key is a cheap refusal and never
  writes a limiter row (review of C3a: with no token in front, counting it let a flood fill the
  table). Forget only clears the cookie, behind no Turnstile.
- **Schema.** Migration 0041 adds `commenters` and five columns on `comments`
  (`commenter_id`, `author_user_id`, `reply_to_id`, `edited_at`, `edit_locked`), nothing backfilled. Each new
  foreign key has a partial index (`WHERE col IS NOT NULL`): a parent delete finds children by
  index (pinned by `crates/worker/src/comments/plan_tests.rs`), and a reader without a key writes no extra
  index row. The `version_comments_update` trigger is recreated to watch the columns a reader can
  see. Migration drill numbers are in the PR.
- **Restore found a latent bug.** `blog restore` dropped tables in name order; with the first
  child table named before its parent's table (`commenters` before `comments`) SQLite failed
  every import ("no such table"). It now drops child tables first.
