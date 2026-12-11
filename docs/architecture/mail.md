# Mail

Outgoing email, through Cloudflare Email Service (`send_email` binding). Core, plain text, **off by default**. Today there is one message: the owner's digest of comments waiting for review (issue #621, phase C6, `docs/decisions/2026-12-10-comments-mail-digest.md`). Reader reply emails (double opt-in, paid plan) are not built.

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
- Never in a mail: a commenter's address (none is stored), browser key, or full comment text. The system log keeps the code (`mail.send_failed`, `mail.no_binding`) only; the service's own error text, which may quote an address, goes to the Worker log only.

## Setting it up (the owner's steps)

Onboard a sending domain for Cloudflare Email, verify the owner's address, add an Email binding named `EMAIL` to the Worker. **Known gap:** `blog deploy` sends only the secrets it inherits (`KEEP_BINDINGS`), so a hand-added binding is dropped by the next deploy; carrying it over needs a drill on a throwaway site and is a follow-up. The guide is `guides/comments.md`.

## Testing

Test builds read `PLUMBLOG_TEST_MAIL_URL` and post the message there as JSON instead of calling the binding, so `mail-digest.test.mjs` covers off by default, token refusal, bad addresses, the backlog rule, spacing, a burst of 30, a refused send and its backoff, a missing address and anonymity mode. **The real `env.EMAIL.send` call is not covered by any test**: it is verified only on a real site.
