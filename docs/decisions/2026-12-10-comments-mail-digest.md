# The owner's comment digest by email (issue #621, phase C6)

Status: Accepted

Context: the owner decided on 2026-12-09 that email goes through Cloudflare Email, in core, off by default. C5 told the owner by webhook; most owners have no receiver for one.

- **Owner digest first, reader replies later.** Reader reply notifications need double opt-in, an unsubscribe route, a table of addresses and the paid-plan gate. They are a separate PR; this one sends only to the owner's own address.
- **A cron job, not a call from the comment route.** Same shape as the webhook notice: the reader's request never calls out, so a flood of spam cannot make the Worker send mail. It reuses the JS gate's single query and `pending_after`.
- **Digest, spaced.** One mail per run at most and one an hour, the newest listed, the rest counted: a burst is one mail, and the cursor moves only after the service accepted the message.
- **Own table, no settings write.** The cursor and backoff live in `mail_state`; settings writes bump the content version and empty the page cache. The table is empty until the switch is turned on (new tables start empty in the upgrade test).
- **Settings are session-only.** A leaked token must not redirect the mail. Anonymity mode keeps it off and forgets the addresses.
- **Binding.** The service is the `EMAIL` Email binding. Nothing was created on any Cloudflare account; `blog deploy` does not yet keep a hand-added binding (follow-up with a throwaway-site drill). The real binding call is untested; test builds use a local receiver.
