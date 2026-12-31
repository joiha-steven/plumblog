# Changing who has an account asks for the password or a passkey

Status: Accepted

**Question.** An installed theme or plugin is trusted code that runs with the signed-in owner's
session. What should that session not be enough for?

**Answer: anything that adds an account or changes another person's access.** Creating an invite,
changing a role, disabling, enabling and deleting a user take the proof that adding a passkey and
creating an API token already take: `current_password`, or an assertion by one of the caller's own
passkeys (`reauth_*`), with the same limits and error codes. Without it, 403 `auth.reauth_required`.

- Enabling asks too: it gives access back.
- The proof is checked last before the write. A bad field (400), a missing user (404), the demo
  account's fixed role (400) and a change to nothing (204) are answered first, so they spend no
  proof. The write still re-checks the caller's session and role inside its own batch.
- `DELETE /api/v1/users/{id}` therefore takes a body: the proof, nothing else.
- An owner acting on their own account through these routes gives the proof as well: one rule per
  route. The admin offers no such button.
- Not asked: revoking an invite and signing out (they only take access away), and editing your own
  profile. API tokens stay refused on all of these routes.
- Every admin page answers `Cross-Origin-Opener-Policy: same-origin` (`entry.mjs`, `secure`), so it
  shares no window group with any page that does not send the header, the blog's own reader pages
  included. Reader pages must therefore never send it.

**What it does and does not do.** A script that has only the session can no longer add an account
or raise a role; it can still edit posts and settings. Code on the site's own origin can also
imitate the admin's prompts, and no check on that origin rules this out. Only an admin on its own
hostname would, which is not planned now: it would change every install's address, sign-in and
passkeys. So the upload question still says to install only what you trust.

**Upgrade.** No data changes. An admin tab opened before the update sends no proof: these five
actions answer "That did not work (auth.reauth_required)" there until the page is reloaded.
