# First-run checklist on Posts (mock, for the owner to review)

Date: 2026-12-06. A draft for the owner's review, not a decision to ship.

What a new owner sees right after creating the account: a card above the Posts list with six steps.

1. Name your site (done when a site title is set; links to Settings).
2. Pick your language (done when a main language is stored; links to Settings).
3. Write your first post (done when any post exists; the New post button).
4. Use your own domain (links to `guides/setup.md`).
5. Connect an AI over MCP (links to `guides/connect.md`).
6. Back up your blog (`blog backup`; links to `guides/backup.md`).

- Each open step has a dismiss button; a finished step shows a check and nothing to dismiss. The card
  goes away when every step is done or dismissed, and "Hide this list" removes it at once.
- Only owners see it (a writer cannot read settings, and the steps are the owner's).
- Steps 4 to 6 cannot be seen from the admin, so they stay until dismissed. An old site that is
  already set up shows 3 of 6 until the owner dismisses the rest or hides the list.
- The component is its own lazy chunk (`web/admin/src/onboarding.ts`), fetched only while the list
  is not hidden; the small saved-state module (`onboarding-state.ts`) is in the shell.
- Built on the real admin with the dev mock only (`?mock=empty` for a brand-new site).

Open questions for the owner:
- Where the dismissed state lives. The mock keeps it in this browser (`localStorage`, per person),
  so a second browser shows the list again. A server setting per owner would follow the person.
- Whether steps 4 to 6 should be detectable (a custom domain is visible to the Worker; a backup is not).
- Whether an existing, already-working site should see the list at all.
