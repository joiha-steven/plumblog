# A comment is announced to webhooks once (fix to migration 0046)

Status: Accepted

Context: `comment_events_update` relied on `edit_locked` ("set by the first approval") to stay silent when a comment goes approved, trashed, approved again. A comment stored already approved (a trusted browser, the owner) never gets `edit_locked`, on purpose: its author may still edit it (migration 0041). So that comment queued a second `comment.approved` (and `comment.replied`). The reply notices (migration 0048) hit the same hole.

- **Remember the comment, not a flag.** New table `comment_events_seen` (one row per comment, deleted with it), written in the same statement as the outbox row; both triggers skip a comment that is in it.
- **Not `edit_locked` at insert.** Setting it for every approved insert would take the editing window away from trusted browsers, a feature, to fix an unrelated announcement.
- **No backfill.** Comments approved before this migration keep the old guard (`OLD.edit_locked = 0` still stays in the update trigger), so the migration writes no existing row. A trusted browser's older comment can still be announced one extra time if a moderator trashes and restores it; a backfill over every approved comment was not worth that rare case.
- **Additive.** A new table; the two triggers are dropped and made again under the same names, so the previous release's Worker, which only writes comments, sees triggers of the same shape.

Consequences: migration 0049; hidden in `version_rules`; test `a comment stored already approved (a trusted browser) is announced once: trash and approve again adds nothing`.
