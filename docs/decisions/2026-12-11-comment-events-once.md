# A comment is announced to webhooks once (fix to migration 0046)

Status: Accepted

Context: `comment_events_update` relied on `edit_locked` ("set by the first approval") to stay silent when a comment goes approved, trashed, approved again. A comment stored already approved (a trusted browser, the owner) never gets `edit_locked`, on purpose: its author may still edit it (migration 0041). So that comment queued a second `comment.approved` (and `comment.replied`). The reply notices (migration 0048) hit the same hole.

- **Remember the comment, not a flag.** New table `comment_events_seen` (one row per comment, deleted with it), written in the same statement as the outbox row; both triggers skip a comment that is in it.
- **Not `edit_locked` at insert.** Setting it for every approved insert would take the editing window away from trusted browsers, a feature, to fix an unrelated announcement.
- **Backfill, once.** The migration writes every comment approved before it into `comment_events_seen` (one idempotent insert-select), so a trusted browser's older comment is not announced one extra time on trash and approve. The cost is one write per approved comment (D1 counts rows written: 30,000 comments are 30,000 writes against the free plan's 100,000 a day, once); the update trigger still keeps its `OLD.edit_locked = 0` guard.
- **Additive.** A new table and a backfill into it; the two triggers are dropped and made again under the same names, so the previous release's Worker, which only writes comments, sees triggers of the same shape.

Consequences: migration 0049; hidden in `version_rules`; test `a comment stored already approved (a trusted browser) is announced once: trash and approve again adds nothing`.
