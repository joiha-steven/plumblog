# Threat model

What plumblog protects, from whom, and where each control and the test that proves it live. A
control without a test is listed as a gap, with its issue. Update this file in the PR that adds an
entry point or changes a control.

## Assets

- **Posts and drafts**: unpublished text, scheduled posts, revisions (D1).
- **Accounts**: password hashes, sessions, passkeys, API tokens (stored as hashes), invites.
- **Owner's privacy**: photo location data, uploaded originals, the anonymity mode's promises.
- **Readers' data**: commenter names, comment bodies, the commenter trust key, hit counts.
- **Secrets**: `SETUP_SECRET`, `WEBHOOK_KEY` (seals webhook signing secrets), `TURNSTILE_SECRET`,
  the release signing key (CI secret only), the owner's Cloudflare token (CLI machine only).
- **The site's integrity**: what readers are served, the Worker code that runs, installed themes
  and plugins.

## Actors and trust boundaries

Each boundary is a place where input from a less trusted side reaches plumblog.

- **Anonymous reader or bot**: any GET, the comment form, the sign-in page.
- **Commenter**: holds a trust cookie for their own comments.
- **Writer**: signed-in user with the writer role. Writers can create, publish, edit and delete any post, upload media and moderate comments (`Permission::roles` in `crates/model/src/lib.rs`). They cannot change settings, themes, plugins or people, and cannot delete another writer's media. Trust a writer with the whole blog's posts.
- **Owner**: everything on the site, including packages, settings and updates.
- **AI agent with an API token, or an MCP client**: acts with the token's scope, never above its
  user's role. Treat what it sends like any writer's input; a leaked token is revoked by the owner.
- **Theme or plugin author**: trusted code once the owner installs it (see Packages).
- **Network attacker**: between reader and Cloudflare (HTTPS, HSTS), or feeding redirects to
  outbound fetches.
- **Supply chain**: crates.io, npm, GitHub releases.
- **Cloudflare**: trusted platform. It holds D1, R2, the secrets and TLS, runs the Worker, and its
  `fetch` is assumed not to reach private networks (#673). A compromised Cloudflare account is out
  of scope: it owns the site.

## Entry points

Paths are from the repo root. "Test" names the test that fails if the control goes.

### Reader pages (public GET)

| Control | Where | Test |
|---|---|---|
| Raw HTML dropped, URL schemes allowlisted | `crates/markdown/src/html.rs`, `crates/markdown/src/link.rs` (`safe_url`) | `crates/markdown/tests/invariants.rs` (every fixture and hostile input); fuzz target `markdown` |
| Security headers on every answer, cache hits and 404s included | `crates/worker/js/entry.mjs` (`secure`) | `tools/worker-test/entry.test.mjs` "security headers on wasm answers..." |
| A theme cannot loosen them | templates make only the body | `tools/worker-test/theme.test.mjs` "a pushed theme cannot loosen..." |
| Cache key is version + path, never the query | `crates/worker/src/pages/cache.rs` | `tools/worker-test/entry.test.mjs` "the Cache API key is...", "the query string is not part of the key" |
| One canonical URL per page | `crates/worker/src/pages/routes.rs` | `crates/worker/src/pages/tests.rs` `routes_parse_to_one_canonical_url`; fuzz target `redirects` |

Reader pages get a `script-src` built from the markup the theme, plugins and core print (inline scripts by hash, external ones by origin, enabled plugins' declared hosts, Turnstile on the comment form); post bodies and comments are never read for scripts. It stops runtime-injected script and one that got past the sanitizer. An installed theme or plugin is still trusted code and prints what it likes: `docs/decisions/2026-12-10-reader-script-policy.md`.

### Admin session

| Control | Where | Test |
|---|---|---|
| PBKDF2 in the browser and on the server | `crates/auth/src/password.rs` | `crates/auth/src/password.rs` unit tests |
| Sign-in limits: Turnstile after 5 failures, lock after 20, per hashed key | `crates/auth/src/ratelimit.rs`, `crates/worker/src/api/limit.rs` | `tools/worker-test/auth.test.mjs` "Turnstile is required after 5 failures...", "20 failures lock...", "30 concurrent wrong passwords..." |
| Turning the bot check on asks for the password or a passkey: it raises the lock from 5 wrong passwords to 20, so a stolen session cannot buy itself more guesses | `crates/worker/src/api/v1/update.rs` (`handle`) | `tools/worker-test/turnstile-admin.test.mjs` "only the owner's own browser session..." |
| Same answer for unknown user and wrong password | `crates/worker/src/api/auth.rs` | `tools/worker-test/auth.test.mjs` "login: unknown user and wrong password answer the same" |
| `__Host-` session cookie, HttpOnly, Secure, SameSite=Strict, stored hashed | `crates/auth/src/session.rs` | `tools/worker-test/auth.test.mjs` "login: ok sets an exact cookie..." |
| Origin check on every write with a cookie | `crates/worker/src/api/mod.rs` (`check_origin`) | `tools/worker-test/auth.test.mjs` "CSRF: POST without or with a foreign Origin is 403..." |
| Admin CSP with a nonce, no inline script | `crates/worker/src/admin.rs` (`csp`) | `tools/worker-test/custom-code.test.mjs` |
| Adding an account or changing one's role or access needs the password or a passkey again | `crates/worker/src/api/v1/users.rs` (`confirm`) | `tools/worker-test/users-reauth.test.mjs` |
| Admin pages share no window group with any page that lacks the header, the blog's own reader pages included (so those never send it) | `crates/worker/js/entry.mjs` (`secure`) | `tools/worker-test/admin.test.mjs` "every admin page is in its own window group..." |
| Roles and permissions per route | `crates/model/src/lib.rs`, `crates/worker/src/api/v1/mod.rs` (`access`) | `tools/worker-test/packages.test.mjs` "only the owner manages packages...", `tools/worker-test/anonymity.test.mjs` "a writer session cannot..." |

### API tokens

| Control | Where | Test |
|---|---|---|
| `plb_` + 32 random bytes, stored as SHA-256 | `crates/auth/src/api_token.rs` | `crates/auth/src/api_token.rs` `new_tokens_are_random_prefixed_and_hashed` |
| Scope never above the role | `crates/model/src/lib.rs`, `crates/worker/src/api/principal.rs` | `tools/worker-test/tokens.test.mjs` "Bearer: read < writer < owner..."; `token_scopes_are_pinned_ordered_and_capped_by_role` |
| Revoked, expired, disabled, unknown: 401 | `crates/worker/src/api/principal.rs` | `tools/worker-test/tokens.test.mjs` "disabled user, expired, revoked, unknown: 401" |
| Creating a token needs the password again | `crates/worker/src/api/tokens.rs` | `tools/worker-test/tokens.test.mjs` "create needs re-auth..." |
| Write limits per user, per minute and per day | `crates/worker/src/limits.rs` | `tools/worker-test/rate-limits.test.mjs` |
| Read limit per user for token reads (REST and MCP); not enforced on the Cloudflare Free plan, whose binding never refuses | `crates/worker/src/api/v1/mod.rs` (`read_limit`) | `tools/worker-test/rate-limits.test.mjs` "token reads" |
| A new token expires: 90 days by default, 365 at most | `crates/worker/src/api/tokens.rs`, `crates/cli/src/token.rs` | `tools/worker-test/tokens.test.mjs` "create"; `crates/cli/tests/api_tokens` |


### MCP (`/mcp`)

| Control | Where | Test |
|---|---|---|
| API token only, never the cookie | `crates/worker/src/api/mcp/mod.rs` | `tools/worker-test/mcp.test.mjs` "no token, a session cookie, a bad token: 401" |
| Origin check against DNS rebinding | `crates/worker/src/api/mcp/mod.rs` (`origin_allowed`) | `tools/worker-test/mcp.test.mjs` "Origin with no site origin set: loopback pages only"; `origin_rule` |
| Tools filtered by the same route access | `crates/worker/src/api/mcp/mod.rs`, `crates/worker/src/api/mcp/tools.rs` | `tools/worker-test/mcp.test.mjs` "a read token lists no write tool" |
| Body and argument caps | `crates/model/src/api/caps.rs` (`MCP_MAX_BODY`) | `tools/worker-test/mcp.test.mjs` "size and shape refusals"; `refuses_bad_arguments` |

### Reader comments

| Control | Where | Test |
|---|---|---|
| Turnstile on every post, refused when not configured | `crates/worker/src/comments/mod.rs` | `tools/worker-test/comments.test.mjs` "not configured..." |
| Per-address limits, checked before siteverify | `crates/comments/src/gate.rs` | `tools/worker-test/comments.test.mjs` "5 valid attempts pass, the 6th is rate_limited...", "a flood of fake tokens..." |
| Same-origin form posts only | `crates/worker/src/comments/mod.rs` (`origin_ok`) | `tools/worker-test/comments-own.test.mjs` "mine: no key, an unknown key, a blocked browser, a cross-site request..." |
| Name, body and link limits; stable check | `crates/comments/src/rules.rs` (`check`) | `crates/comments/src/tests.rs`; fuzz target `comments` |
| Comment Markdown: no raw HTML, http(s) links only, `rel=nofollow ugc noopener` | `crates/markdown/src/comment.rs` | `crates/markdown/tests/invariants.rs` `hostile_comments_render_safely`; `tools/worker-test/comments.test.mjs` "hostile Markdown is stored raw and rendered safe" |
| Commenter key in a `__Host-` HttpOnly cookie | `crates/comments/src/trust.rs` | `crates/comments/src/trust_tests.rs` `the_cookie_is_host_prefixed_secure_http_only...` |

### Outgoing webhooks

| Control | Where | Test |
|---|---|---|
| SSRF policy on save and before every send | `crates/model/src/ssrf.rs`, `crates/webhook/src/deliver.rs` | `tools/worker-test/webhooks.test.mjs` "SSRF: refused URLs save nothing; a tampered row is checked again..."; `crates/model/src/ssrf.rs` unit tests |
| Redirects never followed | `crates/worker/src/webhooks/http.rs` | `tools/worker-test/webhooks.test.mjs` "redirect: a 302 is not followed..." |
| HMAC-signed body; secret sealed under `WEBHOOK_KEY` | `crates/webhook/src/sign.rs`, `crates/webhook/src/deliver.rs` | `tools/worker-test/webhooks.test.mjs` "success: one signed request..." |
| Bounded retries and count | `crates/webhook/src/retry.rs` | `crates/webhook/src/retry.rs` `schedule_is_10_min_1_h_6_h_then_done`; `tools/worker-test/webhooks-api.test.mjs` "at most 15 webhooks..." |

The policy reads the URL text and does no DNS lookup, on purpose: a Worker cannot make `fetch`
connect to an address it looked up first, so a lookup before the send could be answered
differently by the send (DNS rebinding) and would give a check that looks stronger than it is.
Every address written in the URL, in any form (decimal, octal, hex, IPv4-mapped IPv6, NAT64, 6to4,
documentation and protocol ranges), is refused. A public name that points at a private address
is not seen by the policy; what stops it is Cloudflare's `fetch`, which does not reach private
networks. That is a platform property we do not control. Decision 2026-12-10-ssrf-no-dns-step.

### Uploads and media

| Control | Where | Test |
|---|---|---|
| Type sniffed from the bytes, size caps | `crates/model/src/image.rs`, `crates/model/src/api/` | `tools/worker-test/media-files.test.mjs` "text over its 5 MiB cap is 413...", `tools/worker-test/media-chunked.test.mjs` |
| Served with `nosniff` and `CSP: sandbox`; other files as attachments | `crates/worker/src/media.rs` | `tools/worker-test/media-files.test.mjs` "a file used by a published post: anonymous 200 as an attachment, sniffing and scripts off"; `tools/worker-test/media-serve.test.mjs` |
| Unused files private | `crates/worker/src/media.rs` | `tools/worker-test/media-files.test.mjs` "an unused file is a plain 404 to a stranger..." |
| Location stripped; everything under anonymity mode | `crates/model/src/image_strip.rs`, `crates/worker/src/api/v1/media.rs` | `crates/model/src/image_strip.rs` `real_photos_lose_gps_and_keep_orientation`; `tools/worker-test/anonymity.test.mjs` "on: an upload loses every metadata block..." |

Pictures over 20 MiB are scrubbed in the browser and the Worker trusts the flag (tested as such in
`tools/worker-test/media-scrubbed.test.mjs`; tokens may not set it). Decision 2026-12-07 browser scrub.

### Theme and plugin packages

| Control | Where | Test |
|---|---|---|
| Owner only | `crates/worker/src/api/v1/mod.rs` | `tools/worker-test/packages.test.mjs` "only the owner manages packages..." |
| Zip caps (25 MiB, 500 members, no zip64), safe paths | `crates/worker/js/packages-zip.mjs`, `crates/worker/js/packages-check.mjs` (`safePath`) | `tools/worker-test/packages-zip-js.test.mjs` "a zip that breaks a rule is refused..." |
| A signed zip pins its key | `crates/worker/js/packages-zip.mjs` | `tools/worker-test/packages-zip-js.test.mjs` "a signed zip pins its key..." |
| The owner is told what a package's code can do and asked before it first runs | `web/admin/src/packages/consent.ts`, `crates/cli/src/theme/consent.rs` | `tools/admin-test/plugin-server-ui.test.mjs` "switching an uploaded plugin on names it...", `crates/cli/tests/package_consent.rs` |
| Files served sandboxed from `/_pkg/` | `crates/worker/js/packages.mjs` | `tools/worker-test/packages-js.test.mjs` (header pinned) |
| Pushed theme files under `/_theme/` served with `Content-Security-Policy: sandbox` (an `.html` or `.svg` opened directly gets no script on the site's origin) | `scripts/assemble-assets` (the `_headers` rule) | `tools/worker-test/theme.test.mjs` "the page renders with the pushed theme and its assets" |
| CLI theme push refuses secrets and unsafe names | `crates/cli` (`blog theme check`) | `crates/cli` theme tests |
| A server part reaches the blog only through the API its permissions allow, at most 20 calls an event; unknown ops refused | `crates/worker/src/plugin_events/api.rs` | `tools/worker-test/plugin-events.test.mjs` "the API over RPC...", "the call allowance..." |
| Events carry public post fields and ids only; a pending comment sends nothing; `comment.approved` only with `comments.read` | `crates/worker/src/plugin_events/save.rs`, `crates/model/src/plugin_server/event.rs` | `tools/worker-test/plugin-events.test.mjs` "a post saved published...", "a pending comment sends nothing..." |
| The plugin Worker down or silent never blocks a page or a save | `crates/worker/src/plugin_events/rpc.rs` (15 s timeout, after the answer) | `tools/worker-test/plugin-events.test.mjs` "the plugin Worker down or silent..." |

An installed theme or plugin is trusted code: its scripts run on reader pages with the site's
origin, and so with most of the owner's power while they are signed in (it can edit or delete posts and change settings). Changing who has an account, or their role, needs the password or a passkey as well, so the session alone is not enough. That does not make a package safe: code on the site's origin can imitate the admin's own prompts, and only an admin on a separate hostname would rule that out, which is not planned now (`docs/decisions/2026-12-31-account-changes-ask.md`). The owner decides what to install; plumblog checks the package, not its intent. A signature only shows the same author as the previous version. The admin says so before the upload dialog opens. Pushed
themes' static files under `/_theme/` are served by Cloudflare with the `_headers` rules, which
include the sandbox. A theme's own scripts, loaded by its pages, still run: the sandbox only
changes a file opened on its own.

### Update path

| Control | Where | Test |
|---|---|---|
| Release key pinned in the Worker; minisign signature over the list | `crates/worker/src/api/v1/update.rs`, `crates/worker/js/update-minisign.mjs` | `tools/worker-test/update-api.test.mjs` "a bad signature is never offered..." |
| Every file hash-checked against the signed index | `crates/worker/js/update-pack.mjs` | `tools/worker-test/update-api.test.mjs`, `tools/worker-test/update-deploy.test.mjs` |
| Downloads from GitHub asset hosts only, redirects checked | `crates/worker/js/update-fetch.mjs`, `crates/cli/src/release/fetch.rs` | `tools/worker-test/package-updates.test.mjs` "a redirect to a refused host is not followed..."; `redirects_only_to_github_asset_hosts_over_https` |
| The Cloudflare token never leaves the request | `crates/worker/js/update-token.mjs` | `tools/worker-test/update-deploy.test.mjs` "the token is in no answer, log row..." |
| Release signed in CI, verified independently | `.github/workflows/release.yml` | the release job's own `minisign -V` step |
| Dependencies audited, fuzzed nightly | `scripts/deps-audit`, `scripts/fuzz` | `scripts/deps-audit-test`; `check` job `dependency audit`; `.github/workflows/audit-nightly.yml`, `.github/workflows/fuzz-nightly.yml` |

### Setup and first run

| Control | Where | Test |
|---|---|---|
| Strong `SETUP_SECRET` required | `crates/auth/src/setup_secret.rs` | `crates/auth/src/setup_secret.rs` `strong_secrets_pass` and its refusals |
| Wrong codes limited per address; one-time | `crates/worker/src/api/auth/first_run.rs` | `tools/worker-test/auth.test.mjs` "setup: wrong codes count per address...", "setup: right code creates the owner, signs in, consumes the code; second setup refused" |

### Export and anonymity

| Control | Where | Test |
|---|---|---|
| Exports owner-only, never hashes or tokens | `crates/worker/src/api/v1/export.rs` | `tools/worker-test/api-export.test.mjs` access matrix; "users: the raw JSON holds no password hash..." |
| The site's address and Turnstile key are never written through the API; turning anonymity mode on needs the password or a passkey again | `crates/worker/src/api/v1/settings.rs` | `tools/worker-test/api-site.test.mjs` "only blog setup writes origin..."; `tools/worker-test/anonymity.test.mjs` |
| Anonymity mode: owner session only; no sign-in log; media_clean tokens reach nothing | `crates/worker/src/api/v1/anonymity*` | `tools/worker-test/anonymity.test.mjs` |

### Deploy CLI and the owner's machine

`blog` runs on the owner's machine and talks to Cloudflare's API with the owner's token, kept in
the site folder's env file (or the environment). That token needs account-wide D1, Workers Scripts
and R2 Edit, plus Account Analytics Read so the same kind of token can be the blog's stored one
(`crates/cli/src/cloudflare/endpoint.rs`; Cloudflare cannot narrow them to one site).
Whoever holds it can replace the site's code, read or overwrite the database and read every
upload: it is the site. `blog setup` sends it to create the Worker, D1, R2 and Turnstile;
`blog deploy` uploads code, assets and migrations; `blog backup` reads every row and media object
down to the folder; `blog restore` replaces the database from a file.

| Control | Where | Test |
|---|---|---|
| Token never printed, logged or written; error text scrubbed | `crates/cli/src/cloudflare/client.rs` (`scrub`) | `crates/cli/tests/cloudflare.rs` `blog_binary_never_shows_the_token` |
| API base fixed; an override only to loopback http (tests) | `crates/cli/src/cloudflare/client.rs` | `base_override_accepts_only_loopback_http` |
| `blog` warns when the env file holding the token is readable by group or others, or sits in a git repo that does not ignore it (a warning, not a refusal) | `crates/cli/src/cloudflare/envfile.rs` | `envfile.rs` unit tests; `crates/cli/tests/cloudflare.rs` `an_env_file_open_to_others_is_warned_about` |
| The env file, `site.local.toml` and `backups/` never tracked by git | `.gitignore`, `scripts/check` ("site secrets and state stay out of git") | `scripts/check` |
| The release bundle checked against the hash baked into `blog` before deploy | `crates/cli/src/release/` | `crates/cli/tests/deploy/release.rs` `a_tampered_bundle_is_refused_with_a_plain_message_and_nothing_deployed` |
| `blog update` takes only a binary signed by the release key | `crates/cli/src/release/minisign.rs`, `crates/cli/src/release/update.rs` | `crates/cli/tests/update/mod.rs` `a_good_signature_updates_the_binary`, `a_bad_signature_is_refused` |
| A failed smoke check redeploys the previous version | `crates/cli/src/deploy.rs` | `crates/cli/tests/deploy/theme.rs` `a_push_that_fails_the_smoke_check_rolls_back` |


### Backups

A `blog backup` (or `blog deploy --export`) file is plain SQL of every table, written mode 0600
(`crates/cli/src/backup.rs`). It holds password hashes, passkey public keys, API token hashes,
invites, commenter key hashes, comments, drafts, settings and the system log. Webhook secrets stay
sealed under `WEBHOOK_KEY`, which is not in it. Sessions, the sign-in limiter's rows, uploads in
progress and the Worker's generated keys are never written (`crates/cli/src/dump.rs`, `NO_ROWS`).
Keep it as safely as the token: anyone with the file can attack the password hashes offline.
With a backup key (`blog backup key new`, opt in; docs/decisions/2026-12-11-encrypted-backups.md)
the dump, `blog deploy`'s own copy included, is sealed for the owner's X25519 public key (`.sql.enc`, AES-256-GCM in 64 KiB chunks,
`crates/cli/src/seal.rs`), and after `blog backup key push` so is every weekly part the Worker
writes (`crates/worker/js/backup-seal.mjs`). The private key never reaches the site; the public
one sits in the hidden setting `backup_recipient`, which no API reads or writes. No copy carries
that row, and a restore keeps the live one, so an older or plain copy cannot swap the key or turn
encryption off. Media files are not encrypted. Losing the private key loses every copy made for it.

| Control | Where | Test |
|---|---|---|
| Dump and media copies written 0600 | `crates/cli/src/backup.rs` | `crates/cli/tests/backup/mod.rs` `the_database_alone_is_exported_without_a_deploy` |
| No sessions, limiter rows or generated keys in a dump | `crates/cli/src/dump.rs` | `crates/cli/tests/dump/mod.rs` `a_dump_never_carries_sessions_or_limiter_rows_and_still_restores`, `a_dump_never_carries_generated_keys` |
| Media keys must be plain relative paths before any request | `crates/cli/src/backup.rs` | `crates/cli/tests/backup/mod.rs` `an_unsafe_key_is_refused_before_any_request_for_it` |
| Restore refuses a file that is not a dump, a newer schema, or another site's backup without `--allow-other-site` | `crates/cli/src/restore.rs` | `crates/cli/tests/restore/mod.rs` `a_file_that_is_not_a_backup_is_refused_before_any_call`, `a_backup_newer_than_the_code_is_refused`, `another_sites_backup_needs_allow_other_site` |
| Encrypted backups: another key, a cut file, a changed, dropped or moved chunk all fail with their own error before any call; nothing decrypted is written to disk | `crates/cli/src/seal.rs`, `crates/cli/src/restore/sealed.rs` | `crates/cli/tests/seal/mod.rs` `another_key_fails_on_the_first_chunk`, `a_cut_file_is_truncated_never_short`, `a_swapped_or_dropped_middle_chunk_fails`; `crates/cli/tests/restore/sealed.rs` `an_encrypted_file_restores_with_its_key_and_only_with_it`, `a_changed_encrypted_part_is_refused_even_with_its_hash_rewritten` |
| The weekly job seals every part for `backup_recipient`; the Rust and WebCrypto writers read each other's files | `crates/worker/js/backup-seal.mjs`, `crates/worker/js/backup-dump.mjs` | `tools/worker-test/backup-seal.test.mjs`; `crates/cli/tests/seal/mod.rs` `a_part_the_worker_wrote_opens_here`, `a_file_written_here_is_what_the_worker_test_opens` |
| The backup key is never shown or written through the API, and a broken one stops `blog backup`, `blog deploy` and the weekly job instead of writing plain | `crates/store/src/signin.rs` (`BACKUP_RECIPIENT_KEY`), `crates/cli/src/backup/key.rs`, `crates/worker/js/backup-state.mjs` | `tools/worker-test/backup-seal.test.mjs` `the key is never shown or written through the settings API`, `a key on the site that is not JSON...`; `crates/cli/tests/backup/sealed.rs` `a_broken_key_in_the_state_stops_the_backup_before_any_file`, `a_new_key_is_written_once_privately_and_its_public_half_kept`; `crates/cli/tests/deploy/mod.rs` `deploys_own_copy_is_encrypted_when_a_backup_key_is_set` |
| No copy carries the backup key; a restore keeps the live one as it is | `crates/cli/src/dump/rows.rs`, `crates/worker/js/backup-sql.mjs` (`SKIP_ROWS`), `crates/cli/src/restore/recipient.rs` | `crates/cli/tests/restore/recipient.rs` `an_older_copy_never_brings_back_a_rotated_key`, `a_plain_copy_never_removes_the_live_key`, `a_copy_with_a_key_never_turns_encryption_on` |
| Restore resets sign-in: every session ended, every token revoked, unused invites and one-time codes deleted, in the import and again after it | `crates/cli/src/restore.rs` (`credential_reset_statements`) | `crates/cli/tests/restore/mod.rs` `an_uncertain_import_still_resets_the_credentials`, `a_failed_credential_reset_is_an_error_with_the_rerun` |

A restore trusts the file: it is the owner's, and runs as SQL against the site's database.
Passwords, passkeys and webhooks come back as they were at backup time, and so do commenters'
trusted browsers. A plain file (no backup key) is not encrypted; see above.

## Gaps

Each is an open issue; close it with a control and a test, then move the row above.

