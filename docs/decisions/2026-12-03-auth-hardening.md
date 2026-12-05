# 2026-12-03 auth hardening: tokens need re-auth, a known device skips only the site-wide cap

A read-only audit of the backend found five auth weaknesses, none critical or high. All five are
fixed together because they share the re-auth and rate-limit code.

Creating an API token now re-authenticates, the same way adding or removing a passkey does
(`current_password` or a `reauth_*` passkey assertion; without either it is 403
`auth.reauth_required`). A password or login change revokes every API token of the user in the
same write that ends their sessions. Without this, a stolen session cookie could mint an owner
token that outlived the password change meant to lock the thief out. Revoking only owner-scope
tokens was rejected (a writer token is also a foothold), and so was a separate "revoke tokens"
step (someone changing a password after a theft would have to know to take it).

Re-authentication counts on its own rate-limit key, `reauth:<user id>`, plus the address, never on
the login's or the passkey credential's key. Before, anonymous failed sign-ins on a login locked
its owner out of changing the password or adding a passkey. Now the owner is limited only by their
own wrong guesses. A stolen session still gets 5 guesses per window per user, then Turnstile,
which a signed-in page cannot show, so in practice a lock.

A browser that signed in successfully before skips the site-wide sign-in cap (`GLOBAL_CAP`) and
nothing else: the per-address and per-login or per-credential limits still apply (a PM decision).
Without Turnstile, about 10 addresses can fill the cap every window and lock all sign-in; the
owner's own browser now still gets in. The signal is a cookie, `__Host-plumblog_device`
(HttpOnly, Secure, SameSite=Strict, 400 days, renewed at each sign-in) holding its issue time and
an HMAC-SHA256 of it under a per-site key, the internal setting `device_key` (32 random bytes made
at the first sign-in). A signed cookie needs no table or migration, costs one settings read only
for requests that send it, and outlives the session cookie, which is gone exactly when it is
needed. Rejected: a `known_devices` table (a migration and a write per sign-in for the same
answer), a new Worker secret (a setup and deploy change for every site), and keying the cookie by
user (it would identify the user; now it names nobody).

The accepted risk is that anyone who has signed in to the site once (a writer, or a thief) can
carry the cookie to many addresses and skip the cap; the per-address limits still bound each
address. The key is revoked, and with it every known-device cookie, by deleting `device_key`:

- when an owner uses "Sign out other sessions" on the account page (their own browser gets a new
  cookie at once; a writer's sign-out leaves the key alone, since it is site-wide), and
- by `blog admin reset`, in the same batch that ends the owner's sessions.

The next sign-in then makes a new key. No separate "Forget known devices" action: the owner who
suspects a lost device already reaches for "Sign out other sessions", and one button that ends
both is the safer default.

`PATCH /api/auth/me` now goes through the `/api/v1` write counter like the other session-only
auth writes (2026-12-01): a profile edit is a write a stolen session could repeat.

Sessions end at most 90 days after their sign-in: renewal never sets an expiry past
`created_at + 90 days`. A password or login change rotates the session, so it counts as a new
sign-in. `POST /api/auth/logout/others`, behind a "Sign out other sessions" button on the account
page, ends every other session of the user. It needs no re-auth: it only takes access away and must
work at once; a thief using it only signs the owner out, and the owner signing in again and
changing the password ends the thief's session and tokens. A per-session list with names and
addresses was rejected: it stores more about the user for little gain.
