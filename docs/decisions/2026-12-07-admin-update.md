# The admin updater: browser-driven steps, a 0% canary, no downgrades

Date: 2026-12-07. Issue #457; measurements in `2026-12-07-self-update-drill.md`, pack format in
`2026-12-07-update-pack.md`.

- **Token.** By default the owner pastes a Cloudflare API token for each update; the browser
  keeps it in memory only and sends it with each step; it is never echoed, logged or stored.
  An owner-only switch, off by default, stores it as the Worker secret `UPDATE_TOKEN` instead.
  The token can change every Worker and database on the account (Cloudflare cannot scope it to
  one Worker), so a separate account for the blog is recommended either way.
- **One step per request, the browser driving.** The free plan gives a request about 10 ms of
  CPU; every step measured at or under 13 ms. The run lives in R2 between requests, so a lost
  connection resumes at the same step; one run at a time (`run_busy`).
- **Newer releases only.** The gate refuses a release older than or equal to the running one,
  checked when the admin looks for updates, at `verify_sums` and again at `fetch_index`: a
  taken-over admin must not replay an old, genuinely signed but vulnerable release. The trusted
  comment's `version:` must name the release, so a signature cannot move to another version's
  files; the index and blob hashes come from the signed `SHA256SUMS`; `min_from` is enforced.
- **Bindings come from the running version.** The new version keeps every binding the running
  one has (database, bucket, marker, theme, rate limits, stats) and inherits secrets by name
  with `bindings_inherit=strict`; a version without `DB`, `MEDIA`, `ASSETS` or the version
  metadata binding is refused before upload. `blog deploy` adds `CF_ACCOUNT_ID` and
  `CF_SCRIPT_NAME`, which the updater needs and carries on.
- **Canary at 0%, then promote.** The new version is deployed next to the old one at 0% and
  probed with `Cloudflare-Workers-Version-Overrides` until `/healthz` answers with its id
  (the first probes may still reach the old version), up to `MAX_HEALTH_TRIES`. A broken
  release is never public.
- **Rollback and bookmark.** A Time Travel bookmark is taken before the first migration. A
  failed run's `rollback` redeploys the previous version at 100% and offers the bookmark; the
  database is restored only when the owner asks, since a restore drops writes made since.
  Each migration runs as one `D1.batch` (one transaction) with its `d1_migrations` row, so a
  failed file leaves nothing behind.

Rejected: `env.DB.exec` for migrations (it refuses comments and multi-line statements); a
server-side loop running every step in one request (over the CPU limit and not resumable);
deploying straight to 100% (the drill's broken window was 3.4 s of 500s for every visitor).
