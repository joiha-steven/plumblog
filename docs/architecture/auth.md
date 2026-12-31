# Users and auth

## Users and auth

- Two roles. **owner**: everything. **writer**: write, publish, edit and delete any post, upload media and edit any item's alt text but delete only their own media (the owner deletes any: `media.delete_any`), moderate comments, create own API tokens with writer scope. Cannot touch settings (including the site-wide comments switch), themes or users.
- Password (PBKDF2 via WebCrypto) and passkeys (WebAuthn, verified with WebCrypto). Session cookie: HttpOnly, Secure, SameSite=Strict.
- First owner: `blog setup` prints a one-time setup code; the site refuses to create an owner without it. `blog setup owner` creates the owner without a browser by the same route: it stores its own 10-minute code, never shows it, stretches the password as the browser does and calls `POST /api/auth/setup` (docs/decisions/2026-12-08-headless-owner.md, `crates/cli/src/owner.rs`). A site installed
  with the Deploy to Cloudflare button has no `blog setup`: its owner proves itself with the Worker secret `SETUP_SECRET`, set in the button's form (below).
- First-run setup (docs/decisions/2026-12-08-first-run-setup.md, `crates/worker/src/api/auth/first_run.rs`): `POST /api/auth/setup` takes `SETUP_SECRET` in its `code` field, only when no CLI code matched, only while no user exists, and only when the secret is set and not blank. The attempt is limited like a setup code (the same counters, counted before any check, Turnstile, lock). A weak secret
  (`plumblog_auth::setup_secret`: under 20 characters, under 8 distinct, or under 12 left once
  common words, sequences, keyboard rows, repeats and a repeated block are taken out) refuses every
  attempt with 403 `setup.secret_weak`, whatever was sent, and the setup page says how to set a
  stronger one in the Cloudflare dashboard (`admin.auth.err_setup_secret_weak`); nobody can create
  an owner with
  it, a CLI code still works. Otherwise SHA-256 of the secret and of the sent code are compared in
  constant time; a mismatch is a wrong code (`setup.invalid`, counted, logged). A match runs
  `create_first_owner_by_secret`: one batch that refuses once any user exists (so a second claim,
  even with the right secret, is `setup.invalid`; the last owner can never be deleted, so this is
  for good), creates
  the owner, deletes any pending setup code and writes the `origin` setting from that request
  (`https://` and its host; plain `http` only for a local host, as `site::parse` allows) unless one
  is stored. No other request writes `origin`; `site_id` is the random one the setup page's `GET
  /api/auth/params` made (`ensure_site_id`, never overwritten). The secret is never logged, stored
  or returned.
  Turnstile stays off until the owner adds it with `blog setup`, or with a stored Cloudflare token and `POST /api/v1/update/turnstile` (owner session only): setup and sign-in work without `TURNSTILE_SECRET` or a widget.
- Generated keys (`crates/worker/src/generated_keys.rs`, table `generated_keys`, migration 0035): when the `WEBHOOK_KEY` or `LIMIT_KEY` secret is missing or blank, the Worker makes a key of the same form on first need (`WEBHOOK_KEY` when a webhook is created or its secret rotated, never by the delivery cron; `LIMIT_KEY` on the first limited request), with one insert-if-absent and read-back batch,
  so concurrent first requests end with one key, and reads it from there (cached per isolate). With
  the secret set, the table is never read or written, except that a stored `LIMIT_KEY` row beats the
  `WEBHOOK_KEY`-derived master (one read per isolate, "none" cached), so a hand-set `WEBHOOK_KEY`
  keeps live counts. No route, MCP tool, export or backup reads the table (`dump.rs` `NO_ROWS`).
  `blog
  deploy` (`crates/cli/src/generated_keys.rs`), after its migrations and before the version upload,
  makes each key still missing in D1 with the Worker's insert-if-absent (so a key the Worker makes
  meanwhile wins), then puts each row whose secret is missing as that secret with the same value,
  and prints `cli.deploy.key_moved`. The row goes in the first run at least ten minutes after the secret
  was set (`moved_keys` in `site.local.toml` holds the value's hash and that time), and until then every
  run says so (`key_row_later`): without it an isolate of the version from before the secret would see
  neither and make another key. A row not proven equal to its secret (set some other way, or by a run
  that died before recording it) is kept and said
  (`key_row_kept`: it may be the only copy older webhook secrets were sealed with); a failed put
  stops the deploy with the rows in place. `blog setup` runs the same step (a new placeholder script
  gets its keys straight as secrets), so it never replaces a key in use. `blog restore` reads the
  rows just before its import and appends them after the dump, in the same import. The admin updater
  inherits
  only the secrets the running version has, so it works before any `blog deploy`.
- Recovery: `blog admin reset` (whoever holds the Cloudflare token owns the blog). No email recovery.
- `blog admin reset [--login <owner>] --yes [--keep-tokens]` (`crates/cli/src/admin.rs`) needs a set-up folder and the token, holds `.blog-deploy.lock`, and reads before it writes: the Worker's `PLUMBLOG_SITE_ID` binding must equal `script_marker` in state and the D1 `site_id` setting must equal `site_id` in state (recorded by `blog setup`; a folder without it re-runs setup once), else
  `admin.reset_foreign`; a Worker with no such binding (an older setup, or a rollback to a version
  from before it) is `admin.reset_unmarked`: `blog setup` records a marker in state but only `blog
  deploy` puts it on the Worker, so the message says setup, deploy, retry; several active owners and
  no `--login` is `admin.reset_ambiguous` (lists them), a `--login` that is not an active owner
  `admin.reset_not_owner`, no owner at all `admin.reset_no_owner`. Without `--yes` it prints the
  plan (counts of sessions, passkeys, tokens, unused invites, and the other active owners with
  login, role and creation time, printed again after a reset, so an owner an attacker added stands
  out) and stops, `admin.reset_unconfirmed`. Then one D1 request, ordered so any prefix leaves the
  account more
  locked, never more open (the REST query is not documented atomic): password set to NULL (never
  verifies; sign-in answers it like a wrong password, at the same cost, where an unparseable hash
  would be a 500), passkeys deleted, sessions deleted, API tokens revoked (default, since an
  attacker may have minted some; `--keep-tokens` keeps them and says so), every unused invite that
  owner created, of
  any role and age (one made before the reset would still let someone in), the reset code (hash,
  then user, expiry, reset time and the `--keep-tokens` choice: a cut request leaves a hash nobody
  was shown and kills the previous code), and an `auth.owner_reset` log row (user id, what was
  revoked, `via cli`; never the code). The code (20 characters like the setup code) is printed once
  with
  `<origin>/admin/reset` and written nowhere else; a re-run replaces it. Why: the token holder
  already owns the Worker and its data, so the token is the right proof; the attacker is cut off
  when the owner acts, not an hour later when the code is used; the code is shown once so no file or
  log can leak it; 1 h expiry because the owner redeems it right away. Left as they are: other
  users, their
  invites and content; the CLI and guide tell the owner to rotate webhook and other secrets the
  admin shows and to review users and invites after a takeover. Requests in flight: every Worker
  write that creates a credential (session, passkey, API token, invite, password change) carries the
  `Proof` its request authenticated with (the session, the password hash or passkey that verified,
  or the reset
  code) and lands only if that still holds, in the same atomic write; the reset removes all of them,
  so a request that checked before the reset and writes after it creates nothing. If the REST
  request is not atomic and a write lands between its statements, the redeem undoes it: it deletes
  every passkey and session of the owner and revokes the tokens and deletes the unused invites (any
  role)
  created since 10 minutes before the reset time (`OWNER_RESET_SINCE_MARGIN_MS`: a request that
  began before the reset stamps its own start, and the CLI's clock may lead the Worker's), every
  token without `--keep-tokens`. Until the code is redeemed, a passkey added in such a gap still
  signs in; if the owner cannot redeem within the hour, run `blog admin reset` again, which removes
  it.
- Redeeming: `POST /api/auth/reset` (`code`, `login`, stretched `password`, `turnstile_token`) from `/admin/reset`, limited like setup codes (per address, site-wide cap, Turnstile). The hash is compared in constant time, then `redeem_owner_reset` is one atomic write (a Worker binding batch) that checks the code (stored, bound to that user, unexpired) and that the user is still an active owner,
  sets the password (and the login, if changed: the stretch salt holds it), deletes every session
  and passkey of the owner, revokes tokens and deletes invites as above, deletes the reset keys and
  creates this session; `auth.owner_reset_redeemed` is logged. A login another user holds fails that
  write (409 `store.conflict`, field `login`), so nothing changes and the code still works. If the
  check
  fails, `take_owner_reset` spends the code (an expired one is deleted too): a wrong one is counted
  and answers `setup.invalid`; the right one past its expiry is not counted (not a guess, so a late
  owner is not pushed toward Turnstile or a lock) and answers `auth.reset_expired` (the page says to
  run `blog admin reset` again); one whose owner was demoted or disabled since gives nothing and
  answers
  `setup.invalid`.
- Own name (issue #898): `PATCH /api/auth/me` `{display_name}` from the Account page's Change name
  panel (`web/admin/src/auth/profile.ts`), session only like every `/api/auth/` route (an API token
  gets 403, so no MCP tool). The name is trimmed, then 1-100 characters with no control character
  (`fields::display_name`; the admin checks the same first and says which rule failed). A change logs
  `user.changed` with `action` `display_name` and the user id, not the name; the same name again
  writes nothing to the log. The `users` trigger bumps `content_version`, so cached bylines and author
  pages show the new name on the next request; the shell's account entry renames in place.
- Two-step sign-in (docs/decisions/2026-12-14-two-step-sign-in.md): authenticator codes (RFC 6238,
  SHA-1, 6 digits, 30 s, one step of drift; `crates/auth/src/totp.rs`) or one of 10 one-time
  recovery codes (stored as SHA-256). Turned on in Account (`/api/auth/two-step/setup` with the
  password, then `enable` with one code; it ends every other session); new recovery codes and turning
  off need the password and a code. With it on, a right password answers `{two_step, challenge}` and
  no cookie; `/api/auth/login/two-step` takes the challenge once (5 min, 5 wrong codes) and writes the
  session with the password as its proof. A code's time step is never accepted twice (`last_step`).
  Wrong codes count in the sign-in limiter per address, and per user under a growing lock (5 in a
  row lock 15 min, doubling to 24 h; docs/architecture/rate-limits.md). Passkey sign-in, API
  tokens and MCP keys skip it. The secret is sealed in D1 under a key derived from `WEBHOOK_KEY`.
  Lost phone and codes: `blog admin two-step-off --login <login> --yes`; `blog admin reset` clears
  the owner's too. Tables `two_step`, `two_step_recovery`, `two_step_challenges` (migration 0053).
- Writers join through a one-time invite link the owner copies from the admin.
- User admin (`/api/v1/users/{id}/role` `{role}`, `/api/v1/users/{id}/disabled` `{disabled}`, `DELETE /api/v1/users/{id}`, `/api/v1/invites` list, create `{role, expires_at?}` and `DELETE /api/v1/invites/{id}`): `user.manage` and session only (route `session_only`; any token, an owner one included, gets 403 `auth.forbidden`), since a leaked token must not mint owners or lock them out; so none is
  an MCP tool. An invite code is 32 random bytes in base64url, in the create answer only (the admin
  makes the `/admin/invite?code=` link); only its SHA-256 hex is stored, written with the creator's
  session as `Proof`. Creating an invite, changing a role, disabling, enabling and deleting also need
  fresh re-authentication, as adding a passkey does (below; decision `2026-12-31-account-changes-ask`),
  checked last before the write: a bad field, a missing user and a change to nothing spend no proof.
  Revoking an invite only takes access away and asks nothing. In the admin the form stays open on a
  refusal, so what was chosen is kept. Every user-admin write (invite create, role, disable, enable, delete)
  re-checks its actor inside the write (`store::Admin`: a guard in the same D1 batch, the memory
  store under its
  lock): the session still exists (else 401 `auth.unauthenticated`) and its user is still an active
  owner (else 403 `auth.forbidden`, the reason in the log), so an owner demoted or disabled while a
  request runs writes nothing; D1 does not say which guard of a batch fired, so a read after the
  refused write tells the actor's from the last-owner one. Expiry defaults to 7 days, at most 30
  (`api::INVITE_TTL_MS`, `INVITE_MAX_TTL_MS`); the list holds unused invites, expired ones included,
  at most the newest 500 (`api::INVITE_LIST_MAX`; filter, order and bound are in the one query, so
  used invites are never read), and a used one cannot be revoked (one `DELETE ... AND used_at IS
  NULL`; no row is 404 `store.not_found`). The last active (not disabled) owner is never demoted,
  disabled or
  deleted: 409 `user.last_owner`, checked inside the write (a guard statement in the same D1 batch,
  the memory store under its lock), so two owners demoting each other at once leave one. An owner
  may act on themself only within that rule. Disabling deletes the user's sessions and unused
  invites, revokes their unrevoked tokens and deletes a pending owner reset code bound to them
  (`owner_reset_*`
  settings whose `owner_reset_user` is their id) in the same batch, so re-enabling brings none back
  and a disable then enable within the hour cannot reuse a reset code; demoting an owner deletes
  their unused invites, revokes their owner-scope tokens and deletes a pending owner reset code
  bound to them in the same batch (a token's scope is capped by the role only when it is read, and a
  redeem only
  checks that they are an active owner, so a demote then re-promote within the hour would otherwise
  revive both). A role change or disable that changes nothing (same role; already disabled, which
  keeps the first `disabled_at`; already enabled) answers 204 with no body, writes nothing and logs
  nothing; it is decided by a read before the write, so a change racing it lands as if ordered
  after. An
  owner who disables or deletes themself gets the sign-out `Set-Cookie` (`session::clear_cookie`, as
  `POST /api/auth/logout`) with the answer, since that write ended their session. Accepting also
  requires the invite's creator to still be an active owner (a condition of the same statement), so
  an invite minted with a stolen session dies with that owner's access, whatever path demoted or
  disabled
  them. Deleting is refused (409 `store.conflict`) while they author any post; it deletes their
  sessions, passkeys, tokens and the invites they made (used ones too: `invites.created_by` is `ON
  DELETE CASCADE`, so the record of whom they invited goes with them), and clears their name from
  media uploads, revisions, used invites and log entries. Each action logs `user.changed` with
  `action` and ids
  (a role change also `from` and `to`), never the code, only after the write succeeded; a
  self-delete logs no `actor_id` (it would name a deleted user) and the actor's id in the field
  `actor`. Revoking re-checks its actor in the write like the others. Accepted limits: a writer
  disabled while a write of theirs is in flight may see that write complete, since only owner
  actions re-check their actor
  inside the batch (other writes check the credential when the request starts); and deleting a user cascades the invites they created, used ones included, so the record of who invited whom is lost then.
- Login rate limited; Turnstile after repeated failures. Audit log of sign-ins and privileged actions.
- Passwords are stretched in the browser (PBKDF2-SHA256, 600 000 iterations, salt `plumblog:<site id>:<lowercase login>`, so there is no salt lookup to enumerate users); the server stores PBKDF2-SHA256 of that value with a per-user salt and 20 000 iterations (`SERVER_ITERATIONS`), inside the 10 ms budget. Hashes from earlier versions (1 000 iterations, the lowest a stored hash may have; the
  highest is 40 000) still sign in, and that sign-in replaces the hash with a 20 000 one
  (`upgrade_password_hash`, written only while the row still holds the hash that verified, so it
  never undoes a password change or reset that landed meanwhile; a failed upgrade is logged and
  leaves the sign-in working). Two sign-ins of one old account may race: the one whose upgrade did
  not land re-reads the
  user and signs in on the stored hash if the same password verifies against it, else answers a
  wrong password (it really changed). Unknown logins are verified against a dummy at 20 000, the
  cost of a current account, and a wrong password on an older hash is topped up to the same 20 000,
  so timing does not tell which logins exist. Changing a login needs the password, because the salt
  changes.
- Rate limit: attempts per hashed login (or passkey credential id) and hashed IP (IPv6 /64) in a 15-minute window, counted before the secret is checked with one atomic upsert per key (so concurrent attempts each get their own count and at most the threshold reach the check), and on success one write per key taking the attempt back (the login or credential key is cleared, the address keeps its
  earlier failures); the decision uses the attempts before this one: 5 ask for Turnstile (or lock if
  Turnstile is not set up), 20 lock. Refused attempts stay counted but never extend a lock, which
  ends with its window. Unknown logins cost and answer the same as wrong passwords. An address
  already locked is refused from one read, before the site-wide count below, so it never adds to it;
  then the
  address key is counted first; once it is locked the attempt writes nothing more (no login or
  credential key, no challenge), and a key that reached its lock is never rewritten (`ON CONFLICT
  ... DO UPDATE ... WHERE`), so a flood of random logins from one address cannot burn D1's daily
  write quota. Ended rows are reused, and swept 50 at a time by the first attempt of an address's
  window and of the
  site-wide window (the only sweep for attempts without an address); no cron. Turnstile settings are read only when an attempt reaches a threshold. Wrong setup and invite codes count per address with the same thresholds; anonymous passkey sign-in options count per address under their own key, 20 per window (below the site-wide cap, so one address cannot fill it).
- Limiter keys (docs/decisions/2026-12-05-limiter-keys-hmac.md): the key of every address-derived or login-derived limiter row (`login_failures`: sign-in, re-auth, passkey, one-time codes, passkey options, comments; the search limiter's Cloudflare counter) is an HMAC-SHA-256 under a key that is not in D1 (`crates/worker/src/limit_key.rs`), never a bare hash: a bare SHA-256 of an IPv4 is undone in
  minutes, so a copy of the table, a backup or the D1 console would have named who used the site.
  The Worker secret `LIMIT_KEY` (64 hex characters) is the master; `blog setup` creates it once (a
  rerun adds it to a site set up before; until then the Worker derives the master from
  `WEBHOOK_KEY`, logged, and with neither it uses the master it made for itself in `generated_keys`,
  above). The key in
  use derives from the master and an epoch (`limit_key_epoch` setting, `{epoch, at}`, 0 when
  absent), so `blog setup --rotate-limit-key` is a bumped integer, not a secret the CLI would have
  to read back. For 20 minutes after a bump the Worker also derives the previous epoch's key and
  moves each row it touches from the old key to the new one (`LoginLimitStore::adopt_failures`, one
  batch on the
  primary key: larger count, earlier window, an ended window dropped), so a count in its window
  survives and a locked address is not freed by a rotation; a second rotation inside those 20
  minutes drops the counts of the epoch before last (said at the CLI). The search limiter's key
  derives from the master with its own label and does not rotate with the epoch (its counter forgets
  within a minute).
  The in-memory comment check counts by address prefix inside one isolate and stores nothing.
  Upgrading resets live failure counts and locks once: migration `0026` deletes the old bare-hash
  rows, and on a site set up earlier the first `blog setup` afterwards adds `LIMIT_KEY` and so
  changes the master, resetting them a second time. A blank `WEBHOOK_KEY` or `LIMIT_KEY` counts as
  unset; with neither
  secret the master is the generated one.
- Site-wide cap (issue #51): per-/64 keys still let a /48 (65 536 /64s) spend D1's free 100 000 rows written a day, so every anonymous limited attempt (password and passkey sign-in, setup and invite codes, anonymous passkey options) is counted on one fixed key, `global`, in the same 15-minute window, by one statement that writes nothing once the window holds `GLOBAL_CAP` = 50. Without Turnstile
  that bounds sign-in writes to about 40 000 rows a day, lock log rows included (the math is at the
  constant); with Turnstile on, writes past the cap are bounded by solved challenges. A locked
  address (or one at its options limit) is refused before this count, so one address adds at most
  its own threshold per window. At the cap: with Turnstile fully set up (site key, secret, origin)
  the attempt
  must carry a valid token, verified before any write, and then goes through the per-address and
  per-key limits as usual; otherwise 403 `auth.turnstile_required`. Without Turnstile it is 429
  `auth.locked` with no write until the window ends (never extended). The attempt that reaches the
  cap logs `auth.global_cap` once per window. Without Turnstile, many addresses (a /48 sends 5
  failures from each
  of 10 /64s) can keep anonymous sign-in refused for every window they flood; the real protection
  against such lockout floods is Turnstile. A browser that signed in here before is not counted by
  the cap either (decision 2026-12-03, known device): every successful sign-in sets
  `__Host-plumblog_device` (HttpOnly, Secure, SameSite=Strict, 400 days), the issue time, the id of
  the account it was issued to and an HMAC-SHA256 of both under a per-site key (older cookies
  without the id still count for the site-wide cap) (settings `device_key`, 32 random bytes made at
  the first sign-in, internal like the reset keys); a request carrying a valid one skips the
  site-wide count entirely (one settings read, only when the cookie is sent) and keeps the
  per-address limit and a per-login limit of its own: for a password sign-in the login key carries
  the cookie (`login:<login>` plus `device:<cookie>`), but only when the cookie was issued to the
  account being signed into, so a stranger's wrong passwords, which lock the shared per-login key,
  never lock the owner's own browser out of their login, and a cookie from another account opens no
  budget (decision 2026-12-10, owner lock-out); a stolen cookie gets its own 5 tries per window, and
  a made-up one is no cookie; an invalid, expired or foreign one is counted like any
  browser. The cookie names the account it was issued to and nothing else about the person; each
  (time, account) has one spelling (no leading zeros), so a cookie cannot be respelled into a second
  budget. Deleting `device_key` revokes every such cookie (the next sign-in makes a new key): an
  owner's "Sign out other sessions" does it and hands that browser a new cookie, and so does `blog
  admin reset`. Signed-in users are not subject to the cap: their session works, and
  re-authentication (current password for a password or login change, current password or passkey
  assertion to add or remove a passkey, create an API token, change who has an account or turn
  anonymity mode on) keeps only its per-address limit and
  its own per-user key `reauth:<user id>`, never the login's or credential's: anonymous failures on
  a login cannot block its owner's re-auth, and a stolen session's guesses stay limited per user.
  Passkey sign-in at the cap needs one token, for the options request (issue #63; tokens are single
  use):
  its challenge is then stored under the hash of a domain-separated input (`gated`), and a sign-in
  presenting it at the cap consumes it, in the same single atomic take, as the gate proof instead of
  a token; the per-address and per-credential limits still count. It is consumed even when the
  attempt is then refused by those limits, like a token spent on a refused attempt. Only options
  that verified
  a token mint one; it is login-only and single use; a challenge issued below the cap still needs a
  token at the cap. Options stays under the cap because it writes a row, and challenges stay stored
  because stateless ones would lose replay protection for authenticators whose sign counter is
  always 0. Not the Workers Rate Limiting binding (Cloudflare's docs do not state Free-plan
  availability, and
  its counts are per location and approximate) nor a WAF rule (Free plan: 10-second periods only, per zone, not on workers.dev).
- Sessions: random 32-byte token, only its hash stored; cookie `__Host-plumblog_session` (HttpOnly, Secure, SameSite=Strict), 30 days, renewed only on API requests when less than half remains, and never past 90 days from the sign-in (`session::MAX_AGE_MS`; the renewal is capped there, and one that would not extend it writes nothing), so a stolen cookie kept in use still ends. The id rotates on
  sign-in and on password or login change, not on a role change: only an owner changes roles, so a
  role change never raises the caller's own; a password or login change ends the user's other
  sessions and revokes all of the user's API tokens in the same write (a token minted with a stolen
  session must not outlive the change), a disable all of them. `POST /api/auth/logout/others` (the
  account page's
  "Sign out other sessions") ends every other session of the user and answers `{"ended": n}`; for an owner it also forgets every known device (above); no re-auth, as it only takes access away. Every non-GET API request must carry the site's `Origin`.
- Demo mode (docs/decisions/2026-12-06-demo-mode.md): with the Worker secret `DEMO_MODE` = `1`, the writer whose login is `demo` is the demo role: its requests read as an owner and `api::demo::guard` refuses every write (all methods but GET and HEAD, except sign-in, sign-out and the editor preview) with 403 `demo.read_only` before any route runs; webhook URLs, secret-named settings and plugin and
  theme option values reach it as samples; its sign-ins are limited per address, not per login. Without the flag the `demo` login does not exist (no sign-in, no session); an API token of it is refused in both modes.
- Passkeys: attestation `none`, ES256, RS256 and Ed25519 verified with WebCrypto; a small CBOR reader of our own; single-use challenges (32 random bytes, stored hashed) that expire in 5 minutes, consumed even when the ceremony then fails; user verification required; discoverable credentials, so sign-in options name no user; a sign counter that does not increase refuses the sign-in and is logged.
  Failed passkey sign-ins count in the same limiter, keyed by credential id and address; a disabled
  account's passkey answers like an unknown one. The relying party (rp id, expected origin), the
  host a Turnstile token must name and the CSRF `Origin` come from the configured origin (settings
  `origin`: canonical `https://host[:port]`, `http` only for localhost; anything else is a 500): an
  rp id is
  permanent and the Host header is the client's, so there is no fallback; without one, passkeys and
  Turnstile answer 503 `settings.origin_missing` while password sign-in and setup keep working, and
  CSRF compares with the request's own origin. An account without a password changes its login by
  re-authenticating with a passkey (same atomic write and session rotation as a password change;
  refused if
  a password appeared meanwhile), and cannot remove its last passkey (checked inside the delete's
  own write). Adding or removing a passkey re-authenticates: `current_password`, or an assertion by
  one of the user's own passkeys (`reauth_*` fields), limited and counted like sign-in; without
  either, 403 `auth.reauth_required`, so a stolen session cookie cannot plant a key that survives a
  password
  change. `GET /api/auth/me` lists the user's passkeys (added, last used). A key WebCrypto cannot import (an ES256 point off the curve) is refused at registration; one already stored fails sign-in as a counted `auth.passkey_invalid`.
- The first owner is created with the setup code (hash and 24 h expiry in settings) or the `SETUP_SECRET` (above), atomically, only while no user exists. API tokens (Bearer) use the same permission check (AI surface). Logs never hold passwords, stretched values, codes, challenges, tokens or IPs.
- API (`crates/worker/src/api`): every `/api/` request passes the same gate: `Origin` check on non-GET, then the principal (session cookie, or an API token from `Authorization: Bearer`, which skips the `Origin` check), then the route's `auth::require`. A body over its route's cap by `Content-Length` (8 KiB; 480 KiB on `/api/v1` post saves, whose decoded `markdown` is then held to 160 KiB: 413 with
  `field` `markdown`, `max_bytes` and `bytes`) is 413 `api.body_too_large` before it is read; a body
  without `Content-Length` (chunked) is 411 `api.length_required`. Errors are `{"error":"<stable
  code>"}` (plus `"field"` naming the request field at fault, for input errors) with a fixed status
  per code; details go only to the Worker log with the request id. `GET /api/auth/params` gives the
  sign-in
  page the site id (created once, race-safe), the stretch iterations, the Turnstile site key and
  `setup_required` (true exactly while no user row exists, the condition `create_first_owner`
  checks, so a disabled or demoted only owner still reads false; one `SELECT 1 FROM users LIMIT 1`).
  A password or login change is one store write that also ends all the user's sessions and creates
  the rotated
  one, so a failure can never leave a login and its stretched password out of step. Internal settings (setup code hash and expiry, owner reset hash, user, expiry, time and token choice, last backup) are listed once in `store::INTERNAL_SETTING_KEYS`; anything that hands settings to a client or theme filters through `store::public_settings`.
- System log events: sign-in, sign-out, failures (password, passkey, setup, invite and reset codes), locks, passkey added and removed, password and login changes, API token created and revoked, owner reset and its redemption, user admin (invites, roles, disable, enable, delete).
- Measured (issue #9): server-side PBKDF2 x1000 in workerd about 0.09 ms; x20 000 1.5-2.0 ms alone (9 ms with 15 test files running at once), so a sign-in spends about 2 ms of its 10 ms on the hash, and the one sign-in that upgrades an old hash about 2.1 ms; the browser stretch (600 000) about 46 ms in desktop Chromium and 62 ms in Node on the dev machine, so roughly 0.5-1 s on a slow phone.
