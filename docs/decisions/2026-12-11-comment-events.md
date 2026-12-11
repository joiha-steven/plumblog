# Webhook events for live comments (issue #621, phase C7)

Status: Accepted

Context: a plugin or script that answers readers (or tells a commenter their reply landed) needs to
know when a comment becomes visible, and for a reply, which comment it answers.

- **Two events on the existing transport.** `comment.approved` for every comment that becomes
  visible (a moderator's approval, a trusted browser's own comment, an approval that lets a browser's
  other comments through) and `comment.replied` besides for a reply. Same signing, URL guard,
  retries and deliveries list as the other events. A webhook opts in in Settings > Webhooks.
- **A trigger leaves an outbox row, the cron does the rest.** Two triggers on `comments` (insert as
  approved, update to approved) write one `comment_events` row in the statement that approved the
  comment, so no write path (moderation, trusted post, bulk approval) can forget it. They write only while an
  enabled webhook subscribes to either event: a site that does not use them pays one small read of
  the webhooks table per approval and stores nothing. The reader's request and the moderator's click
  never call out; the 10-minute run turns up to 10 rows into deliveries and deletes them in the
  same D1 batch, so a failed run changes nothing and the next run reads the same rows (a worker test
  makes the insert fail with a trigger). The rest of a burst follows in later runs.
- **What leaves the site.** The comment's id, its author's display name, a plain-text excerpt (the
  same `excerpt` as the pending notice), its link on the post page, when it went live, and for a reply the answered
  comment's id and author name; the post's title and link. No email, address, browser key or full text.
- **Edge cases.** A comment trashed or deleted before the run, or whose post is no longer published, is
  dropped without a delivery. Rows left when the last listening webhook is removed or paused are
  dropped without one too. A comment approved before a webhook was added is never sent.
- **Cost.** No new cron trigger; the gate's existing query gets one more `EXISTS` on the (usually
  empty) outbox. The job makes at most five calls (outbox read, webhook list, settings for the links,
  the batch, its log entry), one when the outbox is empty.
- **Not built.** Reader emails for replies (double opt-in, unsubscribe, a free/paid gate) are the next
  phase and will read these same rows.
