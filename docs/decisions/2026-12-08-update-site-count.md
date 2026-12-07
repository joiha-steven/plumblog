# Counting running sites through the update check

Date: 2026-12-08. Follows the admin updater (#457, 2026-12-07-admin-update).

## Decision

- The update check asks `https://updates-plumblog.stevensdesk.com/v1/latest?v=<running version>&via=<cron|admin|update>`
  first, with a 5 s timeout. Any failure (timeout, network, non-200, bad JSON, wrong shape) falls
  back to GitHub's `releases/latest` as before. The URL is one constant (`COUNTER_URL`).
- The answer is as untrusted as GitHub's. Only its tag, date and notes are read; every file URL is
  built from the tag as before (an address in the answer is never fetched, which is safer than
  validating it), so the signature, SUMS, hash, downgrade and `min_from` checks are unchanged.
- A counter that is broken or taken over could keep answering an old valid tag, which the signature
  cannot catch. So an owner's visit to Settings > Update (`via=admin`) asks the counter and GitHub
  at once and shows the newer of the two by version; if GitHub fails, the counter's answer stands.
  An update run's start (`via=update`) only counts: the version it installs is the one the owner
  saw, so a stale counter changes nothing there. Remaining limit: the daily cron is counter-first
  and can be held back by a stale counter, until an owner opens the page (or the 15-minute cache
  is old and they refresh); nothing is installed by the cron, so the cost is a later notice.
- Sent: version and `via`. The blog adds no hostname, site id or identifying header. Cloudflare adds `CF-Worker: <the blog's domain>` to every Worker subrequest and it can't be turned off, so the counter does see the domain; it stores nothing but day, version, via and count, and docs/privacy.md says so.
- The Worker's daily run asks once a UTC day (`via=cron`), last in the run and best effort, so the
  admin also shows a new release without a visit. The day is marked in R2
  (`_plumblog/update/cron-day.json`, a conditional put made before the check), so two cron runs,
  a restart or two isolates never check twice; a failed check waits for tomorrow. R2 over a D1
  setting: the updater's state already lives there, and the cron must not need a migration.
- The counter is a small Worker (`tools/update-counter/`): D1 `hits(day, version, via, n)`,
  written after the answer; a version is kept only if it is `dev` or X.Y.Z (no leading zeros) from
  0.1.0 up to the latest tag the counter knows (its cached GitHub answer), else it is stored as
  `other` (also when GitHub is unreachable and nothing is cached), so a loop of made-up versions
  adds one row, not billions; the rows are bounded by the releases that exist; a bad `via` is
  400 and uncounted. No address, user agent or hostname is stored; Workers logs are off.
- `docs/privacy.md` lists every outbound call of a site. The README and the Update screen say
  nothing new.

## Why

Without a count we cannot tell how many blogs run which version. One daily check per site counts
sites; admin visits alone would undercount badly. D1 over Analytics Engine: exact counts, kept as
long as we want, plain SQL; the volume is far under D1's free writes. A hostname one level under
stevensdesk.com is covered by Universal SSL.

## Cost

The counter is one more address the check depends on, but never a hard one: GitHub answers when it
does not. An update start waits up to 5 s more when the counter hangs.
