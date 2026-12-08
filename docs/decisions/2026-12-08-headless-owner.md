# The first owner without a browser

Date: 2026-12-08. Issue #451. Builds on 2026-12-08-first-run-setup.md.

## Decision

`blog setup owner` takes the setup page's own path, not a second one:

1. It checks this folder's site is ours (Worker marker and site id, as `blog admin reset` does)
   and has no user.
2. It stores a new one-time code in D1 (hash only, 10 minutes, written only while no user
   exists) and keeps the code in memory. It replaces a code `blog setup` printed.
3. It stretches the password as the browser does and sends `POST /api/auth/setup` with the
   site's origin. The limiter, the constant-time compare and the one-owner batch are the
   Worker's, unchanged. No Worker code changed.
4. It signs out the session the answer carries.

The password is asked at a terminal without echo (`rpassword`: turning echo off needs unsafe
code on three platforms), or read from standard input with `--password-stdin`. It is never an
argument or an environment variable. The 12-character minimum is checked by the CLI, because
the site only ever sees the stretched value (as with the setup page).

## Not chosen

- Writing the user row into D1 from the CLI: a second way to make accounts, with its own copy
  of the password hashing and field rules.
- Claiming with `SETUP_SECRET`: only Deploy-button installs have it, and the CLI cannot read it
  back. Such a site runs `blog setup` first, then this.
