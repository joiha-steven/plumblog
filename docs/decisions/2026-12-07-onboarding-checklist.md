# First-run checklist on Posts

Date: 2026-12-07. The owner approved the mock (#392) as shown; this is the real build.

Owners see a card above the Posts list with six steps: name the site, pick the language, write a
first post (these three finish by themselves, read from the real settings and post counts), then
use your own domain, connect an AI over MCP and back up the blog (links to `guides/`).

Decisions:
- Dismissal is per person in this browser (`localStorage`, key per user id). A second browser shows
  the list again; a server setting per owner was not wanted.
- The domain, MCP and backup steps stay until dismissed, with no detection. The admin cannot see
  the first two. The server keeps a `last_backup` record, but it is an internal setting that
  `GET /api/v1/settings` does not return, so the backup step cannot be detected without a new API
  field; that was left out of this change.
- The language step is done when no `site_lang` row exists too: Settings then shows the default
  language as chosen and Save stays disabled, so an older site could never finish it otherwise.
- An already-running site sees the list too, and dismissing works the same.
- Only owners get it: the Posts list loads the chunk for an owner alone, and a person who cannot read
  settings gets nothing. Each step can be dismissed; "Hide this list" removes the card for good, and so does the last
  step being done or dismissed (stored as hidden, so Posts stops loading the chunk and reading settings).
  Focus follows: after a dismissal it goes to the next step's button, else the title; after hiding, to
  the list's filters; a redraw keeps it on the same control.
- The card is its own lazy chunk (`onboarding.ts`), fetched only while the list is not hidden. A failed
  chunk or settings read is logged and the card stays away; the Posts list is never blocked by it.
- Its size is paid through `budgets/2026-12-07-onboarding-checklist.txt`, not the base caps.
