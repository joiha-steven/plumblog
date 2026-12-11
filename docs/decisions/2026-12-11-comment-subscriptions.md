# Readers' reply subscriptions by email (issue #621, phase 3)

Status: Accepted

Context: the owner digest (`2026-12-10-comments-mail-digest.md`) mails only the owner. Readers asked to hear about replies to their comment. That means keeping strangers' addresses and mailing them, so the rules below are about consent, abuse and how little we keep.

- **Double opt-in.** Ticking the box stores a `pending` row only. Nothing else goes to that address until its owner clicks the signed link in one confirmation mail. Anyone can type anyone's address into a comment form; without the confirmation the blog would mail people who never asked, which hurts them and the sending domain's reputation.
- **The cron sends the confirmation, not the comment request.** Same reason as the digest: a reader's request never calls out, so a flood of posts cannot make the Worker send a flood of mail, and the job holds a counted subrequest budget.
- **Delete, never flag.** Unsubscribing deletes the row, switching the feature off deletes the unconfirmed rows, anonymity mode deletes all rows, and an unconfirmed row is deleted after 7 days. A flag would keep an address the person asked us to forget.
- **One confirmation per address per 24 hours, site-wide; a second request in that window is dropped, not delayed.** Delaying would still mail someone who may never have asked, just later. Dropping means a real reader who missed the first mail can try again the next day.
- **One try per confirmation.** A failed send is not retried; the row expires after 7 days. Retries would turn a bounce or a bad address into repeated mail.
- **Workers Paid plan only.** Each confirmation costs subrequests and the free plan's budget is shared with everything else the cron does; mail to strangers also needs a sender the owner has set up with care. Free or unknown plan refuses the switch (`settings.paid_plan_required`).
- **Off while anonymity mode is on.** The mode promises the site keeps no identifying data; turning it on deletes every subscription and the switch.
- **Kept in `blog backup`, never in an export.** The table is hidden (`version_rules`): no page, feed, JSON export, webhook or log carries an address. The backup copies the whole database so a restore loses nothing the owner had.

Consequences: migration 0047 adds `comment_subscriptions` with partial indexes for the job; the setting `mail_replies` is session-only; `GET /api/v1/comments/setup` names what stands in the way (`replies`).
The form posts the pending row; the cron job `mail.subscriptions` mails the confirmations; `/comments/subscription/{confirm,unsubscribe}?t=` take stateless signed links (no token table to keep or leak).
- **Links are signed, not stored.** The MAC covers kind, row, address and creation time under a key derived from the Worker's master key, so no extra secret or table is needed and a deleted row's links die with it. GET never acts (mail scanners prefetch links); POST does, and the one-click POST of RFC 8058 works without a page.
