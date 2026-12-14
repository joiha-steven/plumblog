# Two-step sign-in: authenticator codes, and the secret sealed at rest

Status: Accepted

## Decision

Owners and writers may turn on two-step sign-in: after a correct password the sign-in asks for a
6-digit code from an authenticator app (RFC 6238 TOTP: HMAC-SHA-1, 6 digits, 30 s, one step of
drift either way), or one of 10 one-time recovery codes (16 base32 characters,
`xxxx-xxxx-xxxx-xxxx`). Passkey sign-in skips it (a passkey with user verification is already two
factors); API tokens and MCP keys are not affected.

The 20-byte secret is stored sealed (AES-GCM) in D1, under a key derived from `WEBHOOK_KEY` (the
Worker secret, or the generated key `blog deploy` moves into that secret) with HMAC-SHA-256 and the
label `plumblog two-step secret v1`. The sealed text holds the user id with the secret, and opening
checks it, so a row copied onto another account does not verify. The secret is shown once, during
setup, and never logged or returned after.

## Why

- A D1 copy (a backup, an export, the D1 console, a leaked dump) must not hand out working second
  factors; sealed secrets need the Worker secret too, which is in none of those. Hashing is not
  possible: TOTP needs the secret itself.
- `WEBHOOK_KEY`, not `LIMIT_KEY`: a site set up before `LIMIT_KEY` existed gets one at its next
  `blog setup`, which changes that master; `WEBHOOK_KEY`'s value never changes once made (a
  generated one is moved into the secret as is). A label of its own keeps the two uses apart.
- If the key changes anyway (someone replaces the secret by hand), codes stop verifying and the
  sign-in says the code is wrong; recovery codes (stored as SHA-256, not sealed) still work, and
  `blog admin two-step-off` clears it. Accepted: the same change already breaks webhook secrets.
- A restore keeps the target's key (`generated_keys` rows are re-added, the secret is the
  Worker's), never the backup's: no backup holds it and the CLI cannot read a Worker secret. So
  this site's own backup keeps two-step on (same key) and the run names each user with it on and
  `blog admin two-step-off`, the recovery codes being gone. Another site's backup
  (`--allow-other-site`, different or no site id) has secrets that cannot open here and, with no
  recovery codes, would lock those users out: the import deletes every `two_step` row and the
  run names whom it turned off. Carrying the key sealed in the backup was rejected: it would put
  a second copy of the webhook master in every backup file.
- Recovery codes carry 80 bits: their plain SHA-256 is in every backup, and 50 bits fall to one
  GPU in hours; 2^80 does not, so no key is needed and they still work if `WEBHOOK_KEY` changes.
- Written in `crates/auth/src/totp.rs` (SHA-1, HMAC, HOTP, base32: about 150 lines with the RFC
  vectors as tests) rather than a crate: smaller than any dependency and nothing to audit.
- The QR code is drawn in the admin (`web/admin/src/auth/qr.ts`, loaded only on the setup screen)
  from the `otpauth:` URI the setup answer carries, and nothing is sent to a third party. It was
  first made in the Worker with `qrcodegen`, but the wasm is what every request loads, and the
  whole feature grew it by 30.7 KB gzip; the browser copy costs the Worker nothing. Its tests
  compare it byte for byte with `qrcodegen`'s output.

## Shape

- Sign-in: the password route answers `{"two_step": true, "challenge": <random>}` instead of a
  session when the account has two-step on. The challenge is stored hashed, server side, with the
  password hash that verified; it lasts 5 minutes, dies after 5 wrong codes and is taken once by
  the code route, which then writes the session with that password as its proof (a reset in
  between creates nothing). Nothing in the browser grants access until then.
- A code's step is recorded and never accepted twice (`last_step`, written only if still lower).
- Wrong codes count in the sign-in limiter per address, and per user under a lock that grows:
  every 5th wrong code in a row locks 15 minutes, doubling up to 24 hours; a correct code clears
  it. The sign-in limit (20 a window) let someone with the password try ~1,900 codes a day, each
  covering 3 steps: about 0.5% a day, half the accounts in four months. Per user, so new
  addresses do not help; it now takes years. Kept in a `login_failures` row (no migration).
- Turning on needs one valid code; it ends every other session. Turning off and new recovery
  codes need the password and a current code (or a recovery code).
- `blog admin reset` clears the owner's two-step too: whoever took the account over may have
  turned it on with their own phone.
- Lost phone and codes: `blog admin two-step-off --login <login> --yes`, with the Cloudflare token
  as the proof (the same trust root as `blog admin reset`). No admin path clears another user's
  two-step.
