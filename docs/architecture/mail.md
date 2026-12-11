# Mail

Outgoing email, through Cloudflare Email Service (`send_email` binding). Core, plain text, **off by default**. Two messages today: the owner's digest of comments waiting for review (issue #621, phase C6, `docs/decisions/2026-12-10-comments-mail-digest.md`) and the confirmation of a reader's reply subscription (below). The reply emails themselves are not built.

## Modules

- `crates/mail` (no I/O): `build_digest` writes the message from locale keys (`mail.comments.*`, every language, plural on the count) and `valid_address` is the one address rule. Names, titles and links are flattened to one line, so a reader's text can never add a header or a line.
- `crates/worker/src/mail/`: the job (`mail_job`) and the one place that calls the service (`send.rs`). Comments never call mail: like the webhook notice, the job reads the pending comments (`pending_after`) and mails what is above its own cursor.
- `crates/worker/src/d1/mail.rs`: `mail_state` (migration 0045), one row written when the digest is switched on: `comment_cursor` (newest pending id already mailed), `next_at_ms` (earliest next mail), `failures`, `last_error` (a stable code), `last_sent_ms`. Kept apart from `settings`: a settings write bumps the content version and empties the page cache, a mail must not.

## Settings (Settings > Comments > Email, owner only)

`mail_comments` (JSON bool, default off), `mail_to` (the owner's address), `mail_from` (an address on the sending domain).
`GET /api/v1/settings` leaves `mail_to` and `mail_from` out for an API token and for any role below owner; only the owner's session reads them. All three are session-only keys: a leaked API token must not point the mail elsewhere. An address is one plain address (`valid_address`) or the write is `input.invalid`.
Switching on starts from the newest comment waiting now (`mail_start`: a backlog is never mailed) and is refused with `settings.anonymity_on` while anonymity mode is on; turning anonymity on switches the digest off and deletes both addresses. `GET /api/v1/comments/setup` adds `mail`:
`off`, `on`, `address` (missing or invalid), `binding` (no `EMAIL` binding), `failing` (the last send failed) or `anonymity`, so the admin says what is in the way.

## The job

Runs in the cron's normal slots, after the webhook notice job, behind the same JS gate: the gate's one query also asks whether the digest is on, both addresses are stored, it is past its spacing and has a pending comment above its cursor (`entry.mjs`, `due`; its plan twin is in `comments/plan_tests.rs`). Off, or nothing due, costs the cron nothing extra.
When it runs: read the state and settings (1 query), read the pending comments after the cursor (at most 100), the URL settings, the claim (see below), one send, one state write, one `job.run` entry: `MAIL_FIXED` = 7 subrequests counted high, held by `subrequests::lap(MAIL_JOB, ..)` and `tools/worker-test/mail-digest.test.mjs`.

- One digest per run at most, and at most one an hour (`SPACING_MS`): up to 5 comments by name with a 140-character plain-text excerpt (`plumblog_comments::excerpt`), the rest counted, the count of everything waiting, the link to the queue. A comment is mailed once.
- A run takes the turn before it sends: one compare-and-set pushes `next_at_ms` out by a 5-minute lease, only while it still holds the value the run read.
  Of two overlapping runs one sends; the other logs that it lost the race and does nothing. The cursor moves only after the service accepted the message (also compare-and-set). A refused send leaves it, records `failures` and `last_error`, and retries after 10 minutes, doubling per failure up to 6 hours.
  A failure after a successful send (the state write) is logged and can send the same comments once more; that is the price of never losing one.
- Never in a digest: a commenter's address (only reply subscriptions store one, below), browser key, or full comment text. The system log keeps the code (`mail.send_failed`, `mail.no_binding`) only; the service's own error text, which may quote an address, goes to the Worker log only.

## Reader reply subscriptions (#621 phase 3, `docs/decisions/2026-12-11-comment-subscriptions.md`)

A commenter may ask to be mailed when someone replies. Double opt-in: the comment form stores a `pending` row; a confirmation mail (sent by a cron job, never by the comment request) carries a signed link that makes it `active`. Unsubscribing deletes the row.

**Switch.** `mail_replies` (JSON bool, default off, session-only like the digest keys). Switching on is refused unless it is a bool, anonymity mode is off (`settings.anonymity_on`), the site is on the Workers Paid plan (setting `cloudflare_plan`; free or unknown: `settings.paid_plan_required`, 409) and a valid `mail_from` is stored (`input.invalid`). Off is always allowed.
`GET /api/v1/comments/setup` answers `replies`: what stands in the way first (`anonymity`, `plan`, `address`, `binding`), else `off` or `on`, so the admin can name the reason while the switch is still off. Its one settings read is `replies_gate` (`d1/subscriptions.rs`).

**The form.** The post page reads `GATE_KEYS` in one query when its comment form shows (`pages/db.rs`): switch on, anonymity off, paid plan and a valid `mail_from` set `comments.subscribe`, and `core/comments.html` adds a checkbox (`subscribe`) and an optional address field (`sub_email`, shown by CSS once ticked). Settings writes bump the content version, so cached pages follow the switch.
At post time (`comments/subscribe.rs`): a ticked box with an address that is not one plain address refuses the comment (`comments.form_invalid`) before any D1 read.
After the comment is stored, and only when ticked and the comment is not spam (a blocked browser's; its answer stays `pending`): the Email binding, the gate (1 query), then one `INSERT ... SELECT ... WHERE` (`SUBSCRIBE_SQL`, `comments/subscribe.rs`) that writes only while `mail_replies` is true, anonymity is off and the comment is pending or approved at that instant (2 D1 calls).
An address with an `active` row gets an `active` row at once, no mail. Otherwise the row is `pending` and the same statement caps it: at most `MAX_PENDING` = 200 pending rows site-wide and `MAX_PENDING_PER_BROWSER` = 3 for the comment's browser (`commenter_id`; no IP is kept).
Over a cap the comment still posts and the answer is `pending_nosub` / `posted_nosub` (theme keys `comments.notice_*_nosub`: replies can't be emailed right now); a failed write answers the same and is logged by code. The site-wide cap keeps a flood of fake addresses from pushing real readers' confirmations (2 a run) past their 7 days. An unticked post costs nothing extra.
Addresses are stored trimmed and lower-cased.

**Where the address lives.** Only in `comment_subscriptions` (migration 0047): `comment_id` (unique, `ON DELETE CASCADE`), `email`, `status` (`pending` or `active`), `confirm_sent_at` (ms, NULL until the confirmation is claimed), `created_at` (ms).
Three partial indexes serve the job: unsent pending rows by id, pending rows by age, sent confirmations by address; a fourth, every row by address, serves the insert's active check and the links' confirm-all and unsubscribe-all.
Hidden in `version_rules`: never on a page, in a JSON or reader export, a feed, a webhook payload, a log line or the system log. It is in `blog backup` (the dump copies every table), so a restore keeps subscriptions. No API route reads it; only the Worker's mail code and the owner's database access see it.

**What deletes it.** Unsubscribing (every row of the address), deleting the comment (cascade), the comment going to spam or the trash by any path (moderation, the reader's own delete, a blocked browser's bulk move: trigger `comment_subscriptions_hidden`, migration 0047),
switching `mail_replies` off or deleting the key (every `pending` row; confirmed rows stay and get nothing while off), turning anonymity mode on (every row, and the switch), and 7 days without confirmation (the job).
When a deleted `pending` row had sent the mail that covered others of its address (the 24-hour rule; a covered row has `covered = 1`, and its going changes nothing), trigger `comment_subscriptions_uncover` sets those rows unsent again, so the next run mails them.
**The job** (`mail/subscribe.rs`, `mail.subscriptions`): after the digest, behind the same gate. `due` in `entry.mjs` wakes the wasm when `mail_replies` is true and an unsent pending row exists, or a pending row is older than 7 days (plan twin in `comments/plan_tests.rs`).
The wake check for unsent rows names its index (`INDEXED BY comment_subscriptions_unsent`): left alone the planner walks the age index instead (`d1/subscriptions_plan_tests.rs`). The job's first read (`SUBS_STATE_SQL`) takes the gate's settings, the site's language and title and both EXISTS in one query; idle, that is all it costs.
Then: expired pending rows are deleted even with the switch off; if the gate is shut (`replies_word` is not `on`), stop. Else at most 2 unsent rows, oldest first, only of a pending or approved comment on a published post (`UNSENT_SQL`; a row whose post went back to draft waits unmailed, and wakes the gate, until it is mailed after republishing or expires).
Per row one claim (`CLAIM_SQL`): sets `confirm_sent_at` only while unsent and only if no confirmation went to the same address in the last 24 hours. Claimed: one send, never retried (a failure logs its code and the row expires).
Refused: the row is covered (`COVER_SQL`): it takes the time of the confirmation its address already got, so it leaves the unsent index without moving the 24-hour window, stays pending for that mail's confirm link, and turns active if the address confirmed meanwhile. The `IS NULL` keeps a row another run just claimed, so two overlapping runs mail a row once.
`SUBSCRIBE_FIXED` = 10 subrequests counted high (state, purge, URL settings, link key, unsent read, 2 x (claim + send), `job.run`), held by `subrequests::lap` and `comment-subscribe-confirm.test.mjs`.
The mail (`plumblog_mail::build_confirmation`) carries both links and the headers `List-Unsubscribe: <unsubscribe link>` and `List-Unsubscribe-Post: List-Unsubscribe=One-Click` (RFC 8058). The address is only the mail's `to`: never in a log line, the system log or a return value.

**Reply notices** (migration 0048, `comments/reply_mail.rs`, `mail/reply.rs`, job `mail.replies`). A reply is a comment with a `parent_id`; the comment it answers is `COALESCE(reply_to_id, parent_id)`.
When a reply becomes visible (inserted approved, or approved from another status) and that comment has an `active` subscription at that instant, and `mail_replies` is true, triggers `comment_reply_mail_insert` and `comment_reply_mail_update` leave one row in `comment_reply_mail` in the same statement, so no write path can forget it.
The table is hidden in `version_rules`. Nothing else is queued: a pending subscription, a waiting reply or the switch off writes nothing.
The row is kept after the job handles it (`state`: queued, sent, skipped, failed): `comment_id` is UNIQUE and the triggers skip a comment that has a row, so approved, trashed, approved again never mails twice. `edit_locked` cannot do this: a reply stored already approved (trusted browser, owner) never sets it, and setting it at insert would take the author's edit window away.

`due` in `entry.mjs` wakes the wasm when a row is queued and fewer than `DAILY_CAP` notices went out in 24 hours (a test holds the two numbers equal). The job runs after the confirmations, behind the same gate.
It runs only on the gate's "yes" (`webhooks::gate_says_yes`; both jobs wait for a failed or unknown gate, which keeps the pre-render's share: `r2cron-budget.test.mjs`; in the daily slot the answer is unknown, so a waiting row goes on the next run).
Its first read (`STATE_SQL`) takes the gate's settings, the site's language and title, whether a row is queued and how many notices went out since a day ago, both from partial indexes; idle that is all it costs.
With the gate shut (`replies_word` is not `on`: switch off, anonymity, free plan, no sender, no binding) the queued rows are closed unsent (`skipped`), so a mail is never sent late for an old reply.
**Limits.** At most `BATCH` = 3 rows a run and `DAILY_CAP` = 100 notices in 24 hours (Cloudflare Email Service includes 3,000 sends a month on Workers Paid, about 100 a day, and starts an account on a lower daily limit that grows with its history).
Past the cap the rows wait, but a row queued more than a day ago is closed `skipped` unsent: a notice that late is no use, so a burst never mails days late.
A subscription gets one notice an hour: a later reply to the same comment is `skipped`, so a 200-reply thread sends one mail an hour at most, and its first mail already links to the thread. The claim statement checks the hour and the cap itself (`CLAIM_SQL`), so two overlapping runs cannot both pass; a claim that changes nothing leaves the row queued for the next run to decide.
**Retries.** A claim marks the row `sent` at once (so two overlapping runs cannot both mail it, and the cap and the throttle count it), then sends. A refused send puts the row back to `queued` (`RETRY_SQL`) for a later run, up to `MAX_ATTEMPTS` = 3 claims, then `failed` and a log line.
The `job.run` entry counts `sent`, `skipped`, `retried` (refused, will be tried again) and `failed` (given up). A crash between claim and send loses that one notice.
Else the oldest rows are read in one query (`ROWS_SQL`) with their recipient: the active subscription on the answered comment.
The row is only skipped, nothing mailed, when the reply is no longer approved on a published post, the answered comment is gone or hidden, the subscription is gone or no longer active, the reply came from the same browser (`commenter_id`) as the answered comment, or the reply's own subscription is for the same address.
Per row one claim (`DELETE`, so two overlapping runs mail it once) then one send, never retried: a failure logs its code and the notice is lost, as a bounce should not repeat. A burst of replies drains over several runs (the send cap; the rest stay in the outbox).
The mail (`plumblog_mail::build_reply_notice`, locale keys `mail.reply.*`) names the replier and the post, quotes the reply's excerpt (it is public), links to `post#c<id>` and carries the subscription's unsubscribe link and the headers `List-Unsubscribe` and `List-Unsubscribe-Post: List-Unsubscribe=One-Click` (RFC 8058).
The unsubscribe link is the answered comment's row link, so one click removes every row of the address. The address is only the mail's `to`.
`REPLY_FIXED` = 11 subrequests counted high (state, URL settings, link key, rows, 3 x (claim + send), `job.run`), held by `subrequests::lap` and `comment-reply-mail.test.mjs`. The switch needs the Workers Paid plan, whose subrequest cap is far above the free plan's 50 that the job budgets share.

**Links** (`plumblog_mail::token`, `comments/links.rs`). `t=<row id>.<mac>`, the MAC an HMAC-SHA-256 (hex) over `kind|id|email|created_at` under `limit_key::mail_link_key` (the master key with its own label, not rotated). No address is in the URL; a link works only for its row, kind and address, and dies with the row.
`GET|POST /comments/subscription/confirm?t=` and `/comments/subscription/unsubscribe?t=`. A malformed `t` reads no row; else one read of the row, the MAC recomputed and compared in constant time. GET shows one button that posts to the same URL and changes nothing (mail scanners open links).
POST confirm sets `active` on every pending row of the link's address inside its 7 days (`CONFIRM_ALL_SQL`; again is harmless), so a second comment's choice covered by the first mail is never dropped. POST unsubscribe deletes every row of the address (`UNSUBSCRIBE_ALL_SQL`: the reader asked to stop the mail), and so does a mail app's one-click POST (`List-Unsubscribe=One-Click`, 200).
The link names one row; the address stays out of the URL. A bad MAC, a missing row, the wrong kind or a confirm of a pending row past 7 days all get the same neutral page (`subscription.gone`), so a link never tells whether an address is subscribed.
Unsubscribing works with the switch off and in anonymity mode. No cookie, no same-origin check (mail apps post cross-site); a request changes only its token's address's rows (`writes::OTHER`). A POST over 1 KiB is 413.
The page is the theme's (`subscription.html`, page kind `subscription`; core ships the default, see themes.md), rendered as a reader 404 is: site language, menus, the reader CSP from its script policy. Answers add `no-store`, `noindex`, `no-referrer`.
The words are core keys (`subscription.*`) passed in as text, so every theme says the same. A one-click POST (body `List-Unsubscribe=One-Click`, urlencoded or multipart) gets an empty 200 and no page: it never waits on the theme.

## Setting it up (the owner's steps)

Onboard a sending domain for Cloudflare Email, verify the owner's address, add an Email binding named `EMAIL` to the Worker. **Known gap:** `blog deploy` sends only the secrets it inherits (`KEEP_BINDINGS`), so a hand-added binding is dropped by the next deploy; carrying it over needs a drill on a throwaway site and is a follow-up. The guide is `guides/comments.md`.

## Testing

Test builds read `PLUMBLOG_TEST_MAIL_URL` and post the message there as JSON instead of calling the binding, so `mail-digest.test.mjs` covers off by default, token refusal, bad addresses, the backlog rule, spacing, a burst of 30, a refused send and its backoff, a missing address and anonymity mode.
`comment-subscribe-confirm.test.mjs` covers the confirmation (once, its links and headers, the 24-hour rule), the link pages (GET changes nothing, every bad link neutral, one-click), the 7-day expiry, the off switch, anonymity mode and where the address never appears. **The real `env.EMAIL.send` call is not covered by any test**: it is verified only on a real site.
