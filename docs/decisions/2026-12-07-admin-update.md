# The admin updater: browser-driven steps, a 0% canary, no downgrades

Date: 2026-12-07. Issue #457; measurements in `2026-12-07-self-update-drill.md`, pack format in
`2026-12-07-update-pack.md`.

- **Token.** By default the owner pastes a Cloudflare API token for each update; the browser
  keeps it in memory only and sends it with each step; it is never echoed, logged or stored.
  An owner-only switch, off by default, stores it as the Worker secret `UPDATE_TOKEN` instead.
  The token can change every Worker and database on the account (Cloudflare cannot scope it to
  one Worker), so a separate account for the blog is recommended either way.
  Cloudflare's secrets API builds a version from the newest upload and deploys it; when that
  upload is not the deployed version (a failed or rolled back canary, or a split deployment) it
  refuses with error 10215 (drill on a throwaway Worker). The switch checks the same first and
  answers `update.newest_not_live`, a plain sentence instead of a Cloudflare error.
- **One step per request, the browser driving.** The free plan gives a request 10 ms of CPU.
  Measured on a real Cloudflare **paid** account (the #499 drill), CPU per step:
  `upload_version` 75-77 ms, `start` 22-27, `assets_session` 14-16, each asset batch 12-24,
  `migrate` 6-18, health checks 7-38, the rest 7-14. So most steps are over the free limit and
  `upload_version` far over it. On a real **free** account (drill 2026-12-08, three runs
  0.1.2 to 0.1.3 to 0.1.4 to 0.1.5, 5-file asset batches): `upload_version` 53-94 ms, `start`
  20-38, `assets_session` 10-17, each asset batch 12-26, `migrate` 8-15, health checks 4-35,
  probes 3-36, the rest 5-40. Every request ended `ok` (no `exceededCpu`, no retry) and each run
  promoted in about 50 s. Cloudflare did not cut a request at 10 ms, but how far it lets one go
  over is not documented. So the `blog update` fallback below is a safety net for a release
  whose steps grow, not a path any run needed. If free cuts a step,
  the request dies before it writes state. The run stays at that step with its lease, which
  frees after 180 s. A step cut before the bookmark can be cancelled. A step cut after
  migrations can be abandoned once it has made no progress for a while; the run then fails
  and shows the restore point. A step that is always cut never finishes: that site must update
  with `blog update`. The run lives in R2 between requests, so a lost connection resumes at the
  same step; one run at a time (`run_busy`).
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
- **Canary at 0%, then promote.** The new version is deployed next to the old one at 0%. A
  broken release is never public.
- **The browser probes, the server holds the proof.** A Worker cannot fetch itself on
  workers.dev (drill: 5/5 answered 404), so the admin's browser makes the health call: at
  `health` the run answers `probe` (path `/api/v1/update/probe`, the override header and its
  value, a random nonce kept in run.json). The browser POSTs the nonce there with the header,
  as the owner's session with CSRF like any write, so the request runs on the new version. Only
  that version can write the proof: the route checks the run waits at `health`, its own
  `CF_VERSION_METADATA` id is the run's new version and the nonce is the run's, then stores
  `{version_id, nonce, at}` as the internal setting `update_probe` (no migration; never
  answered or writable through the settings API). `next` promotes only on a proof matching
  version and nonce, clears it, and otherwise counts a try. A broken canary cannot write it,
  an old version still answering right after the deployment is refused (probe again), and a
  client that only claims success changes nothing. Rejected: trusting the browser's report of
  status and `x-plumblog-version` to promote (a taken-over admin, or a bug in the admin, could
  promote a broken version).
- **A time window, three passes, and rollback on its own.** The real-Cloudflare drill
  (2026-12-07) showed override requests still reaching the old version 40-60 s after the canary
  on a real blog Worker (about 4 s on a tiny one); 10 probes 2 s apart failed a good canary.
  Now the admin probes every 3 s and shows the seconds; promote needs `HEALTH_PASSES` = 3
  proofs in a row, each for a fresh nonce handed out by the check before; a probe that reached
  the old version or nothing is neither pass nor fail and starts the streak over. The
  browser's report (`seen`: status and `x-plumblog-version`, which every probe answer carries,
  errors included) is trusted only to fail: a 5xx from the new version itself is
  `health_failed`. No streak within `HEALTH_WINDOW_MS` = 180 s of `canary_at` (or 120 checks,
  a net under a clock that never moves) is `health_timeout`. Both put the previous version back
  at 100% at once and end the run `rolled_back`, bookmark kept: visitors never saw the canary,
  and the database changes stay until the owner restores them. Only `HEALTH_PASSES` proofs in
  a row inside the window promote: once the window (or the check cap) is over, every check is
  `health_timeout`, even one that would complete the streak, so a release never promotes on a
  late or short streak (review of #499; before, a streak could finish past the window). Only a `contract-tests` build can shorten
  the window (`PLUMBLOG_TEST_HEALTH_WINDOW_MS`); a release build reads no variable.
- **Cancel stops at the bookmark.** Up to `bookmark` nothing in D1 changed, so `cancel` drops
  the staged files and ends the run. From `migrate` on it is refused (`update.cannot_cancel`):
  the owner continues, or after a failure rolls back the code (once a canary was deployed) and
  restores D1 from the bookmark with the CLI.
- **A stuck run can be abandoned.** Between the bookmark and the canary a run can stick:
  cancel is refused, nothing is deployed to roll back, and a Free-plan CPU kill or a refusal
  Cloudflare repeats leaves it `running`, so `start` and the token route answer `run_busy`
  forever (review of #499). Two exits: at `upload_version` a 4xx that is not about the token
  (not 401/403, a token code, 10215, a spent completion JWT, 408 or 429) fails the run
  `cloudflare_error`; and the run answers `can_abandon` once it is running with a bookmark,
  before `deploy_canary`, with no live lease and no step run for over `STALL_MS` = 10 min
  (`moved_at`, stamped by every step that ran; a refused request does not count). The owner's
  `abandon` then ends it `failed`, code `stalled`, bookmark kept, so the page shows the
  restore command and "Done, start over". Refused (`update.run_busy`) otherwise. Rejected: a
  shorter limit (a step can hold the 180 s lease; retries need room) and abandoning after the
  canary (the canary may be deployed: roll back instead).
- **Rollback and bookmark.** A Time Travel bookmark is taken before the first migration. A
  failed run's `rollback` redeploys the previous version at 100% and offers the bookmark; the
  database is restored only when the owner asks, since a restore drops writes made since.
  Each migration runs as one `D1.batch` (one transaction) with its `d1_migrations` row, so a
  failed file leaves nothing behind.
- **A completion JWT is spent once.** `upload_version` drops it from the run whenever its
  request was sent, whatever came back; the retry opens a fresh assets session for the same
  manifest, whose JWT completes since Cloudflare has every file (else the run goes back to
  `upload_assets`). Rejected: `keep_assets`, which keeps the assets of whichever version was
  uploaded last, possibly the old ones.

Rejected: `env.DB.exec` for migrations (it refuses comments and multi-line statements); a
server-side loop running every step in one request (over the CPU limit and not resumable);
deploying straight to 100% (the drill's broken window was 3.4 s of 500s for every visitor).
