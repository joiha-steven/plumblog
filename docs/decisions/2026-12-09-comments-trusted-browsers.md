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
  Refusals reuse `auth.forbidden` (not yours, no key) and `comments.closed` (window over); the
  readable messages are C3's.
- **One route.** Edit, delete and forget post to the comment form's own URL with `action=`, so the
  route table is unchanged and each write passes the same Turnstile and per-address gate (a wrong
  key costs a D1 read like a post does). Forget only clears the cookie.
- **Schema.** Migration 0041 adds `commenters` and four nullable columns on `comments`
  (`commenter_id`, `author_user_id`, `reply_to_id`, `edited_at`), nothing backfilled. Each new
  foreign key has a partial index (`WHERE col IS NOT NULL`): a parent delete finds children by
  index (pinned by `crates/comments/tests/plan.rs`), and a reader without a key writes no extra
  index row. The `version_comments_update` trigger is recreated to watch the columns a reader can
  see. Migration drill numbers are in the PR.
- **Restore found a latent bug.** `blog restore` dropped tables in name order; with the first
  child table named before its parent's table (`commenters` before `comments`) SQLite failed
  every import ("no such table"). It now drops child tables first.
