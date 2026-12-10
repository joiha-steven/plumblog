# Owner notices for waiting comments (issue #621, phase C5)

Context: the admin shows how many comments wait; the owner also wants to be told elsewhere. Email is
phase C6; this is the part that needs no sending domain.

- **One more webhook event, no new transport.** `comment.pending` joins the post events: same
  signing, URL guard, four attempts, deliveries list and system log. A webhook opts in in Settings >
  Webhooks. Nothing here needs a setting of its own.
- **Only the cron sends, in batches.** The reader's request never calls out, so a spam flood cannot
  make the Worker call a receiver. Each 10-minute run queues at most one delivery per subscribed
  webhook: how many are new, up to 5 by name, the rest counted, and how many wait in all. The price is
  a delay of up to 10 minutes (the owner accepted it, 2026-12-10). The daily run skips it (its
  subrequest budget is the daily jobs'); its comments go in the next run.
- **Nothing is announced twice, nothing is lost.** Each webhook has `comment_cursor`, the newest
  comment id it was told about (migration 0043, additive: a default). The delivery insert and the
  cursor move are one D1 batch, each guarded by "the cursor is still what I read", so overlapping
  runs queue it once, and a failed batch moves nothing: the next run tries again (a worker test
  makes the insert fail with a trigger). A webhook starts from the newest comment waiting
  when it is created or switched on (the cursor only rises), so an old backlog of unswept spam is
  never announced; the migration does the same for existing rows. Approving, rejecting, editing or restoring a comment sends nothing.
- **What leaves the site.** One function (`plumblog_comments::excerpt`) strips markup (tags, comments,
  `<script>` and `<style>` with their content), leaves entities as typed (never decoded into markup),
  removes controls and bidi overrides, collapses whitespace and cuts at 140 characters without
  splitting an emoji, flag or accent. The display name goes through it too. No email, address, browser
  key or full text. The guide says it goes to whatever URL the owner set.
- **Cost.** No new cron trigger. The JS gate gets one more `EXISTS` in its existing query (a pending
  comment above an enabled `comment.pending` webhook's cursor): no extra call, and an idle site stays
  idle. When woken, the job makes at most five calls (webhook list, one pending read, settings for
  the links, the batch, its log entry), one if nobody listens. The pending read and the gate use the
  partial index `comments_pending_id`; plan tests pin both.
- **Not built.** Telegram and Discord need a relay (they do not accept a signed JSON body); the guide
  says so and points to email (C6) as the no-setup way. A per-user notice and a count of listening
  webhooks in Settings > Comments are left out: the block there links to Webhooks.
