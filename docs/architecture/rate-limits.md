# Rate limits and the write table

- API token reads (#672, decision 2026-12-10-token-reads-and-lifetime): every `GET` of `/api/v1`, every MCP read tool and every `/media/<id>` read, called with an API token, asks the `WRITE_LIMIT` binding on its own
  key `read:user:<id>` (`limits::read_key`, `v1::read_limit`): the plan's write numbers (300 per 60 s, 600 on paid), one count per user whatever its tokens, apart from the writes' key. Over:
  429 `api.rate_limited`, `Retry-After: 60`, logged like a write refusal. Sessions are not counted (the admin loads many lists at once; a session is not a standing credential). No D1 count,
  which would cost a row written per read, so on the Free plan, where the binding never refuses (#197), reads of a leaked token are bounded only by Cloudflare's own request limits; a missing
  binding allows. A token minted by `POST /api/auth/tokens` or `blog token create` expires after `api::TOKEN_DEFAULT_TTL_DAYS` (90) when no expiry is named, and at most
  `api::TOKEN_MAX_TTL_DAYS` (365) ahead is accepted (400 `input.invalid`); tokens made before keep their own expiry (or none) until revoked.
- Rate limits (`plumblog_model::api::RateLimit`, numbers from the plan table, `crates/worker/src/limits.rs`). A binding's numbers are fixed at deploy, so every deploy declares the free ones and the paid plan,
  exactly twice as much, counts a caller over its limit on a second key (`<key>#2`, `RateLimit::buckets`): the plan chosen in Settings applies at once, with no deploy (decision 2026-12-14-plan-probe).
  Cloudflare's Workers Rate Limiting binding, which counts per data centre and approximately, in fixed windows. `SEARCH_LIMIT` 30 per 60 s per client (60 on the paid plan) on anonymous searches wasm answers (`pages/search_limit.rs`); cache hits, answered by entry.mjs before wasm, are never counted. Every miss is counted; one over the limit is still answered when its session
  or API token validates (`resolve_read_only`, only then, so a search under the limit costs no D1 read; over the free numbers the plan is read, for the paid second key, at most once in ten seconds per isolate), so a forged `Cookie` or
  `Authorization` header is refused like any other. Key `search:` + hex SHA-256 of the address prefix (IPv4 /32, IPv6 /64, `plumblog_auth::ratelimit::ip_key`); the address is never stored or logged.
  Over: 429, `Retry-After: 60`, `Cache-Control: no-store` (so neither cache
  keeps it), plain text `error.search_rate_limited` in the path's language, else the first `Accept-Language` match, else English: no system log entry, as a bot would turn refusals into D1 rows; one Worker log line with the request id. `WRITE_LIMIT` 300 per 60 s (600 on paid) on every API and MCP route but GET, and on the session-only writes a stolen session could repeat to mint rows, `POST
  /api/auth/tokens` and both passkey steps `POST /api/auth/passkey/register/options` and `/register/verify` (`api::counted_auth_write`, #235: counted before the body is parsed, reserved and settled exactly like an `/api/v1` write; not revoking a token, which writes only a token not yet revoked, so once per counted create, and must work when a runaway token used up its user's day), per user
  (`write:user:<id>`: all of a user's tokens and sessions share one count, since a signed-in writer can mint tokens at no cost, #235; the owner's own signed-in session counts its minute apart on `write:user:<id>:session`, so the owner's tokens at the limit, an agent or an import, never block the editor), checked after access and before input and side effects (uploads in `v1::check_before_body`,
  before the body is read): 429 `api.rate_limited`, `Retry-After: 60`, and an `api.limit_refused` system log entry (warning; error code `api.rate_limited`) at most once a minute per caller, whatever the code: the caller's minute is claimed in D1 (`log_claims`, primary key (write key, minute), `INSERT OR IGNORE`, so a repeat writes 0 rows; claims older than the minute before go in the same batch),
  not with a binding, since bindings do not refuse on Free. Because they do not, writes are also counted in D1 (issue #197, migration 0018): when the binding allows (or is missing), one upsert on `rate_counts` (one row per user: `minute`, `n`, `day`, `day_rows`) counts the write and refuses, writing 0 rows (measured with D1's `meta.rows_written` in `rate-limits.test.mjs`), when the minute already
  holds 300 or the UTC day's `day_rows` plus `api::WRITE_ROWS_ESTIMATE` (40, about one draft save) would pass the owner setting `write_daily_rows` (default 25 000, 0 to 1 000 000, read inside the same statement; a signed-in owner session only, never a token: 403); an allowed write reserves those 40 rows in its day in the same statement, so writes running at once cannot all pass while the day is
  just under the cap. A new minute or day resets its count on the same row, so nothing is ever deleted and the table holds one row per caller that ever wrote; a write stamped with an older minute or day (a slow clock) counts into the stored one, so skew never resets a full counter. Windows are fixed minutes, so up to twice the limit can pass across a minute boundary, accepted as with the binding.
  After the write, the rows the request wrote (the sum of `meta.rows_written` over its D1 statements, batches included) plus 1 for the adding statement replace the reservation (`day_rows` gains that total minus 40, never going below 0), so an allowed write costs 2 rows more than before and a refusal none. The day cap counts every user's API tokens, the owner's included (agents, MCP, on the owner's
  row), and every non-owner session; the owner's own signed-in session skips it (still counted per minute, on its own row; it reserves and adds nothing), because a long writing day of autosaves can pass it (a draft save measured 42 rows written, a post create 38, local D1; an editor autosave, which sends only title and body, 33 on a post with 3 tags and 26 for its first, creating save, measured
  2026-11-30 in `rate-limits.test.mjs`, which asserts only that length does not change it: at one save per 3 s pause that is about 3 000 saves, 2.5 hours of nonstop pausing, before the Free 100 000). What still passes the cap: each request in flight by its rows beyond its 40 reserved (a draft save measured 42, so 2; at most 300 a minute are in flight), and a request reserved before 00:00 UTC whose
  rows settle after it counts in no day (its reservation fell with the old day); a write stamped with a day older than the row's (a slow clock) keeps its 40 instead of its rows, as settle finds the row on another day. Over the day cap: 429 `api.daily_write_limit` with `resets_at` (ms, next 00:00 UTC) and `Retry-After` until then, logged like `api.rate_limited`; the editor names it and the reset
  time. A D1 error in the counting upsert or the settle allows the write and logs to the Worker log (`console_error`), not the system log, which would fail with it; but when the upsert refused and the follow-up read of which limit fails, the write stays refused, answered as the minute's 429 (a 60 s retry is the safe guess), and logged the same way. A missing binding (older deploy, `blog theme
  dev`, a plan without it) allows and warns once per isolate; a `limit()` that fails allows and logs. `blog deploy` binds both (`type: ratelimit`, `namespace_id` from the script marker, `deploy::ratelimit_namespace`, so sites never share counters); `tools/wrangler.dev.toml` binds them for tests. If Cloudflare refuses the upload with a 4xx (not 401, 403 or 429) whose error names the ratelimit
  binding type or a `RATE_LIMITS` binding (`deploy::ratelimit_refused`), deploy uploads the same version once more without them, prints `cli.deploy.rate_limits_off` with Cloudflare's refusal (status, codes and messages, the API token and assets JWT hidden, at most 500 characters), keeps that text as `rate_limits_refusal` with `rate_limits_off` in the deploy record and adds `rate_limits = off` and
  `refusal` to the `system.deploy` log row (nobody has seen that refusal yet); that version runs with search and write limits off (missing bindings allow), the daily upload cap still applies. Any other upload error, or a failed second upload, fails the deploy as before. Cloudflare's real wording of such a refusal has not been seen (the Free plan accepts the bindings). Honestly, against D1's Free
  allowance of 100 000 rows written a day (Cloudflare D1 pricing, checked 2026-11-30; over it, D1 refuses queries until 00:00 UTC): one user, through any number of tokens and sessions (the owner's tokens included), spends at most about 25% of it a day with the default, plus the overshoot above; four or more such users together, or the owner's own session, still can exhaust it; revoke a leaked
  token. Not enforced on the Free plan (issue #197): a drill on 2026-11-29 (Free account, data centre HKG, a throwaway site) deployed the bindings (then three, with a since-removed `REFUSAL_LOG_LIMIT`) and Cloudflare accepted them (the version lists them), yet 36 sequential, 121 parallel, 40 one-second-apart and 60 later searches from one address all got 200, 65 `limit()` calls on one key in 26 s
  all returned `success: true`, and 310 token writes in 48 s got no 429. Our upload metadata (`{name, type: "ratelimit", namespace_id, simple: {limit, period}}`, namespace id a positive integer string) is the shape wrangler 4.160.0 sends, so the cause is not our config. A second drill on 2026-11-30 deployed a minimal Worker twice, by `wrangler deploy` and by our upload path, with the same binding
  read back (10 per 60 s): 30 sequential, 30 five minutes later and 40 parallel calls on one key were all allowed on both, while `wrangler dev` refused after 10; the platform, not our upload, is why. On Free, then, anonymous search is not limited at all: what bounds it is the search cache (entry.mjs answers repeats without wasm), the 100-character query and 20-result caps, and the Workers request
  allowance itself; API writes are limited by the D1 counter above; what protects R2 is the daily upload byte cap below, which the same drill showed refusing (429 `media.daily_quota` at a 105-byte cap). `wrangler dev` does enforce the bindings, so tests cover the refusal path.
- Daily upload cap (exact, D1): uploads and sizes reserve their body length (an upload in parts: its whole declared length when it starts; aborting gives back the parts never stored) in `upload_usage` (one row per UTC day, migration 0014, no pruning needed) with one statement that refuses to pass the cap, after every input check and before R2. The cap is the setting `upload_daily_bytes`: integer
  bytes 0 to 2^40 (0 stops uploads), default 2 GiB (R2's free 10 GB takes five days to fill), owner only and session only (`api::SESSION_ONLY_SETTINGS`), so a leaked owner token cannot lift it; a value outside the range is 400 `input.invalid`, a stored one is ignored for the default. `GET /api/v1/reference` lists it under `settings` (key, type, min, max, default) and its routes under
  `session_only_keys`, which is what an admin field builds on. Over: 429 `media.daily_quota` with `limit_bytes`, `left_bytes`, `resets_at` (next 00:00 UTC) and an `api.limit_refused` entry (error code `media.daily_quota`) at most once a minute per caller, like write refusals, since an encoder backfilling sizes past the cap retries hundreds of times. A put R2 refuses gives its bytes back; bytes of
  an object stored and then removed (a lost race, a failed row) stay counted. `GET /api/v1/media/usage` (tool `media_usage`; `media.upload`, so owner and writer sessions and tokens, not a read token) answers `{used_bytes, limit_bytes, left_bytes, resets_at}` for the current UTC day from the same `daily_cap` the upload path applies: two D1 reads (the setting, then one `upload_usage` row by primary
  key; `d1_upload_usage_reads_one_row`). The admin shows it in Settings > General (owner only) under the field "Daily upload limit": GB (binary, like every size the admin shows) with one decimal and the unit after the number (0 to 1024; empty deletes the key and means the default, with no placeholder that could read as a value; 0 turns uploads off), saved as whole bytes with the session-only
  `PUT`; the form does not wait for the usage read, whose line says it is loading in room kept for its longest text (so Save never moves), takes the latest of overlapping reads, reads again when the connection returns, and says so when it cannot be read while the field still works. Text the number field cannot read ("1e") is refused, not saved as empty. A stored value the Worker ignores shows as
  empty (the default), and a cap under 0.1 GB keeps two significant digits so it never reads as off. Settings writes are sent without the client's rate-limit retry: a 429 shows at once with the server's wait. Both screens give the reset as local time plus 00:00 UTC. Upload rows and the "make sizes" run name the refusal in plain words: `media.daily_quota` says the limit is reached only when nothing
  is left, and otherwise that the picture is bigger than what is left (both numbers), with when uploads open again; a limit of 0 says uploads are off and names no time, in the upload row and the sizes run; it has no Retry button, and ends the whole backfill. The admin client (`api/client.ts`) retries a write answered 429 `api.rate_limited` once after `Retry-After` (the wait lives in
  `api/retry.ts`, loaded only on that 429, to keep it out of the shell every page loads; likewise the picture calls `upload`, `addVariant` and `original` live in `api/media-client.ts`, loaded on the first upload, sizes run or original, so no page load fetches it; if it does not load, offline is a dropped connection that a retry recovers from, online means a deploy renamed it: `outdated`, worded as
  "the admin was updated" with a reload) (at most 60 s, 60 s when absent; uploads and sizes send their file again; GET and daily-cap refusals never retry; a second 429 shows "too many changes in a minute").
- Two-step codes (`/api/auth/login/two-step`, turning off, new recovery codes) count per address (and site-wide at sign-in) like any sign-in, and per user under their own lock, with no known-device
  share on purpose: unlike a login, a known browser must not get more guesses at the second factor. Every 5th wrong code in a row locks the user's codes for 15 minutes, then 30, 60 and so on, at most 24 hours
  (`CODE_LOCK_*` in `plumblog_auth::ratelimit`, `plumblog_store::GrowingLock`); while locked every code is refused unchecked (429 `auth.locked`), from any address. A correct code clears it; the count is forgotten 30 days after its last change.
  One `login_failures` row under the HMAC of `twostep:<user id>` holds it, no new table: `count` is the wrong codes in a row, and `window_start` is the lock's end (or the last wrong code) plus 30 days minus
  the 15-minute window, so the shared sweep and reads keep the row exactly as long as it matters. The count goes up before the code is checked, in one statement that writes nothing while locked, so
  parallel guesses get at most 5 checks per lock. Each wrong code writes an `auth.two_step_failed` log entry (never the code; `wrong` and, when it starts a lock, `locked_minutes`), and `GET /api/auth/me`
  gives the count as `two_step.wrong_since_sign_in`, shown on the Account page. So someone who has the password can lock the code step; the owner then changes the password, or signs in with a passkey.
  A changed limit key (a new epoch, or `blog deploy` turning the generated key into `LIMIT_KEY`) carries rows over only for 20 minutes, so a longer code lock then starts again at 15 minutes: accepted, since only the operator changes the key.
- Writes and what limits each: every request the Worker answers that writes to D1 or R2. The `/api/v1` rows come from the route table the router dispatches on; the rest from `crates/worker/src/writes.rs`, and a test fails when this table differs from them.

<!-- write-routes:begin: generated by crates/worker/src/writes.rs; BLESS=1 cargo test -p plumblog-worker writes:: -->
| Method | Path | Who | Protection |
|---|---|---|---|
| POST | `/api/auth/login` | anonymous | sign-in counters |
| POST | `/api/auth/login/two-step` | anonymous, sign-in challenge | sign-in counters |
| POST | `/api/auth/setup` | anonymous, setup code | sign-in counters |
| POST | `/api/auth/reset` | anonymous, reset code | sign-in counters |
| POST | `/api/auth/invite/accept` | anonymous, invite code | sign-in counters |
| POST | `/api/auth/passkey/login/options` | anonymous | options counter |
| POST | `/api/auth/passkey/login/verify` | anonymous | passkey counters |
| POST | `/api/auth/password` | session | re-auth counters |
| POST | `/api/auth/two-step/setup` | session | re-auth counters |
| POST | `/api/auth/two-step/recovery` | session | re-auth counters |
| POST | `/api/auth/two-step/disable` | session | re-auth counters |
| POST | `/api/auth/two-step/enable` | session | write counter |
| POST | `/api/auth/passkey/register/verify` | session | write counter + re-auth |
| DELETE | `/api/auth/passkey/{id}` | session | re-auth counters |
| PATCH | `/api/auth/me` | session | write counter |
| POST | `/api/auth/logout` | session | session only |
| POST | `/api/auth/logout/others` | session | session only |
| POST | `/api/auth/passkey/register/options` | session | write counter |
| POST | `/api/auth/tokens` | session | write counter + re-auth |
| DELETE | `/api/auth/tokens/{id}` | session | once per token |
| POST | `/mcp` | token | write counter (write tools) |
| POST | `/{slug}/comments`, `/{lang}/{slug}/comments` | anonymous | comment gate |
| POST | `/{slug}/comments/preview`, `/{lang}/{slug}/comments/preview` | anonymous, same origin | preview cap |
| POST | `/comments/subscription/confirm`, `/comments/subscription/unsubscribe` | anonymous, signed link | one row per signed link |
| GET | `/api/*` (any route) | session | session renewal |
| GET | `/*` (reader pages) | anonymous | page store |
| GET | `/api/auth/params` | anonymous | once per site |
| GET | `/api/v1/update` | session, `settings.manage` | release cache |
| any | `/__contract`, `/__seed`, `/__option`, `/__moderate`, `/__preview`, `/__instance`, `/__webhooks/*`, `/__crypto`, `/api/__probe/*` | test builds | test builds only |
| POST | `/api/v1/posts` | token or session, `post.write` | write counter |
| PATCH | `/api/v1/posts/{id}` | token or session, `post.write` | write counter |
| POST | `/api/v1/posts/{id}/trash` | token or session, `post.write` | write counter |
| POST | `/api/v1/posts/{id}/restore` | token or session, `post.write` | write counter |
| DELETE | `/api/v1/posts/{id}` | token or session, `post.write` | write counter |
| PUT | `/api/v1/tags/sections` | token or session, `settings.manage` | write counter |
| POST | `/api/v1/tags` | token or session, `post.write` | write counter |
| PATCH | `/api/v1/tags/{id}` | token or session, `post.write` | write counter |
| DELETE | `/api/v1/tags/{id}` | token or session, `post.write` | write counter |
| POST | `/api/v1/tags/{id}/merge` | token or session, `post.write` | write counter |
| POST | `/api/v1/series` | token or session, `post.write` | write counter |
| PATCH | `/api/v1/series/{id}` | token or session, `post.write` | write counter |
| DELETE | `/api/v1/series/{id}` | token or session, `post.write` | write counter |
| POST | `/api/v1/series/{id}/merge` | token or session, `post.write` | write counter |
| POST | `/api/v1/media/uploads` | token or session, `media.upload` | write counter + upload cap |
| PUT | `/api/v1/media/uploads/{id}/parts/{n}` | token or session, `media.upload` | write counter |
| POST | `/api/v1/media/uploads/{id}/complete` | token or session, `media.upload` | write counter |
| DELETE | `/api/v1/media/uploads/{id}` | token or session, `media.upload` | write counter |
| POST | `/api/v1/media` | token or session, `media.upload` | write counter + upload cap |
| PATCH | `/api/v1/media/{id}` | token or session, `media.upload` | write counter |
| DELETE | `/api/v1/media/{id}` | token or session, `media.upload` | write counter |
| POST | `/api/v1/media/{id}/variants` | token or session, `media.upload` | write counter + upload cap |
| POST | `/api/v1/comments/{id}/reply` | token or session, `comment.moderate` | write counter |
| PUT | `/api/v1/commenters/{id}/status` | token or session, `comment.moderate` | write counter |
| PUT | `/api/v1/comments/{id}/status` | token or session, `comment.moderate` | write counter |
| DELETE | `/api/v1/comments/{id}` | token or session, `comment.moderate` | write counter |
| POST | `/api/v1/webhooks` | token or session, `settings.manage` | write counter |
| PATCH | `/api/v1/webhooks/{id}` | token or session, `settings.manage` | write counter |
| DELETE | `/api/v1/webhooks/{id}` | token or session, `settings.manage` | write counter |
| POST | `/api/v1/webhooks/{id}/secret` | token or session, `settings.manage` | write counter |
| PUT | `/api/v1/users/{id}/role` | session, `user.manage` | write counter + re-auth |
| PUT | `/api/v1/users/{id}/disabled` | session, `user.manage` | write counter + re-auth |
| DELETE | `/api/v1/users/{id}` | session, `user.manage` | write counter + re-auth |
| POST | `/api/v1/invites` | session, `user.manage` | write counter + re-auth |
| DELETE | `/api/v1/invites/{id}` | session, `user.manage` | write counter |
| PUT | `/api/v1/redirects` | token or session, `settings.manage` | write counter |
| DELETE | `/api/v1/redirects` | token or session, `settings.manage` | write counter |
| PUT | `/api/v1/settings/{key}` | token or session, `settings.manage` | write counter + re-auth |
| DELETE | `/api/v1/settings/{key}` | token or session, `settings.manage` | write counter |
| PUT | `/api/v1/site/icons/{size}` | token or session, `settings.manage` | write counter |
| PUT | `/api/v1/themes/{name}/options/{key}` | token or session, `theme.manage` | write counter |
| DELETE | `/api/v1/themes/{name}/options` | token or session, `theme.manage` | write counter |
| PUT | `/api/v1/plugins/{name}` | token or session, `plugin.manage` | write counter |
| POST | `/api/v1/plugins/{name}/uninstall` | token or session, `plugin.manage` | write counter |
| PUT | `/api/v1/plugins/{name}/options/{key}` | token or session, `plugin.manage` | write counter |
| DELETE | `/api/v1/plugins/{name}/options` | token or session, `plugin.manage` | write counter |
| PUT | `/api/v1/update/token` | session, `settings.manage` | write counter + re-auth |
| POST | `/api/v1/update/token/view` | session, `settings.manage` | write counter + re-auth |
| POST | `/api/v1/update/turnstile` | session, `settings.manage` | write counter + re-auth |
| POST | `/api/v1/update/run` | session, `settings.manage` | write counter |
| POST | `/api/v1/update/probe` | session, `settings.manage` | write counter |
| PUT | `/api/v1/packages/blobs/{sha}` | token or session, `theme.manage` | write counter |
| POST | `/api/v1/packages/themes` | token or session, `theme.manage` | write counter |
| POST | `/api/v1/packages/zip` | token or session, `theme.manage` | write counter |
| POST | `/api/v1/packages/update` | session, `theme.manage` | write counter |
| PUT | `/api/v1/packages/themes/active` | token or session, `theme.manage` | write counter |
| PUT | `/api/v1/packages/plugins/active` | token or session, `plugin.manage` | write counter |
| DELETE | `/api/v1/packages/themes/{author}/{name}/{version}` | token or session, `theme.manage` | write counter |
| DELETE | `/api/v1/packages/plugins/{author}/{name}/{version}` | token or session, `plugin.manage` | write counter |
| DELETE | `/api/v1/packages/plugins/{author}/{name}` | token or session, `plugin.manage` | write counter |
| POST | `/api/v1/packages/plugins/{author}/{name}` | token or session, `plugin.manage` | write counter |
| POST | `/api/v1/plugins/jobs/deploy` | token or session, `plugin.manage` | write counter |

- write counter: the `WRITE_LIMIT` binding, then a D1 count per user (all its tokens; a non-owner's sessions too): 300 on the free plan, 600 on paid per 60 s, and the rows its writes wrote today under the setting `write_daily_rows` (default 25000 on the free plan, 400000 on paid; each write reserves 40 first); the owner's browser session has its own minute row (`write:user:<id>:session`) and no day cap, so a token can't block the owner's saves. Anonymous: 401 before any count.
- write counter + upload cap: the write counter, checked before the body is read, then the daily byte cap `upload_daily_bytes` (default 2 GiB on the free plan, 20 on paid) before R2.
- write counter (write tools): tool calls that write dispatch through `/api/v1`, so the write counter (and the upload cap) apply; reads and protocol messages write nothing.
- sign-in counters: D1 `login_failures` counters per login or code and per address in a 15-minute window, counted before the secret is checked: Turnstile after 5 failures, locked at 20; site-wide cap of 50 on the free plan, 200 on paid anonymous attempts a window, past it each needs Turnstile (a browser with a valid known-device cookie is not counted there).
- options counter: each call writes a challenge row: 20 per address per 15-minute window, inside the site-wide cap of 50 on the free plan, 200 on paid.
- passkey counters: D1 counters per address and per credential, as sign-in, inside the site-wide cap of 50 on the free plan, 200 on paid.
- re-auth counters: the current password (or, for passkeys, one of the user's own passkeys) is re-checked and counted like sign-in (Turnstile after 5, locked at 20), outside the site-wide cap.
- write counter + re-auth: the write counter, before the body is parsed, then re-auth (as above); adding a passkey also needs a fresh challenge from `register/options` (also counted).
- comment gate: Turnstile, then a D1 count of 5 per address per 10 minutes (only attempts with a valid token count), size caps; a malformed token is refused before any D1 read or fetch; a well-shaped garbage token costs one siteverify fetch (#236), at most 20 per address (IPv4 /32, IPv6 /64) per 10 minutes per isolate (`comments::CHECKS_PER_WINDOW`, counted in memory so a flood still writes no row), then `comments.rate_limited` before the call.
- preview cap: writes nothing: same origin, 60 per address per 10 minutes per isolate in memory, then `comments.rate_limited`.
- session only: a signed-in session writes its own rows; no count, so signing out always works (a login or password change in `PATCH /api/auth/me` is re-checked like re-auth).
- once per token: a signed-in session revokes its own unrevoked token, so at most one write per token it created (counted); not counted itself, so a token that used up its user's day can still be revoked.
- session renewal: at most one D1 write per session per half lifetime (`session::needs_renewal`); media and search read sessions without renewing.
- page store: a cache miss of a 200 page with no credentials puts one R2 copy (key per deployed version, content version, theme and path; no query string), so writes are bounded by the pages that exist, not by requests; a failed put adds a system log row.
- once per site: the first call creates the site id setting (`ensure_site_id`); every later one finds it and writes nothing.
- release cache: an owner session only; rewrites one R2 object (the latest release and its signed files, under `_plumblog/update/`) when it is older than 15 minutes or the owner asks again (`refresh`).
- one row per signed link: a POST changes only the row its checked token names.
- test builds only: compiled only with the `contract-tests` feature and enabled only by a variable tools/wrangler.dev.toml sets; never in a release.
<!-- write-routes:end -->
