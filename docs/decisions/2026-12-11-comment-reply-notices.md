# Reply notices to subscribers (issue #621, phase 3b)

Status: Accepted

Context: phase 3a (`2026-12-11-comment-subscriptions.md`) keeps confirmed addresses. This phase mails them when their comment is answered.

- **A trigger fills an outbox; the cron mails it.** Same shape as `comment_events` (migration 0046): the trigger runs in the statement that approves the reply, so no write path (moderation, a trusted browser, the reader) can forget the notice, and a reader's request never calls out. The trigger writes only while the switch is on and the answered comment has an active subscription at that instant, so a site that does not use the feature pays one small settings read per reply.
- **Who is mailed: the author of the comment answered, and only them.** Not the whole thread: a subscription is to replies to one's own comment. A reply to a reply notifies the author of the reply answered (`reply_to_id`), as the page shows it.
- **Never the reply's own author.** Same browser (`commenter_id`) or the same address on the reply's own subscription is skipped, so answering yourself, or replying from another browser with your address, sends nothing.
- **The gate is checked at send time too.** Switching off or turning anonymity on drops the waiting rows unsent: mail about an old reply after the owner turned the feature off would break the promise the switch makes.
- **Limits: 3 a run, 100 a day, one an hour per subscription.** Cloudflare Email Service includes 3,000 sends a month on Workers Paid and starts an account on a lower daily limit, so 100 a day keeps one busy thread from spending the month (and the owner's own mail) at once. A subscription gets one notice an hour; later replies to the same comment are skipped, not folded (the claim statement checks the hour and the cap itself, so overlapping runs cannot both pass; a row queued over a day ago is dropped, not mailed late): the first mail links to the thread, and queueing them would only delay the same mail.
- **Three tries, then give up.** A refused send goes back to the queue for a later run; after 3 claims the row is `failed` and logged. The row is kept (not deleted) in every state: its UNIQUE `comment_id` is what stops a second notice after approved, trashed, approved again. `edit_locked` cannot be that memory: a trusted browser's reply is stored approved and never locked on purpose (its author may still edit), so setting it at insert would change that feature. Migration 0046's `comment_events` has the same hole for webhooks; this change does not touch it.
- **The excerpt is in the mail.** Unlike the confirmation, the reply is already public, and a notice with no words would only send readers to look. The subscriber's address is never in a page, log or system-log entry.
- **One-click unsubscribe on every mail** (RFC 8058), the answered comment's row link: it deletes every row of the address.

Consequences: migration 0048 adds `comment_reply_mail` and two triggers; job `mail.replies` after `mail.subscriptions`; locale keys `mail.reply.*`; `due` wakes on an outbox row.
