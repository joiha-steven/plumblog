# The daily check for package updates

Date: 2026-12-08. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456, step E.

**Decision.** An installed theme that names an `update_url` in its `theme.toml` is asked once a
day which version a site may update to. The check only finds and caches; nothing is installed
(that is the admin's one click, a later step).

- **Index.** `update_url` serves JSON: `{"id": "<author>/<name>", "versions": [offer...]}`. An offer
  is `version`, `url` (the zip), `sha256` (64 lowercase hex), `size` (bytes), `api {min, max}`,
  optional `min_from` and `changelog`. A document that is not a JSON object, whose `id` is not the
  package's, whose `versions` is missing or not a list, or lists over 100 offers, is refused whole.
  An offer of the wrong shape is skipped alone, and logged.
- **Which offer.** `plumblog_model::package_index::pick`: strictly newer than the active version
  (never a downgrade or a reinstall), `api` holding the core's theme api, the active version at
  or above `min_from`, a zip address `check_update_url` accepts, a size from 1 byte to 25 MiB.
  A site on a stable version is never offered a pre-release (`pre_release`); one on a pre-release
  follows newer pre-releases and stables.
  The newest such offer wins, whatever the order. Each offer left out is logged with a code.
  The active version is the one installed as `active`, else the newest installed.
- **The request.** GET only. No cookie, `Referer`, `Origin` or site address; the one header is a
  fixed generic `User-Agent`. Redirects are never followed by the runtime: each `Location` is
  resolved and passes `check_update_url` before it is fetched, at most 3 hops, so a redirect to a
  private or loopback host is refused, not fetched. The index is capped at 64 KiB: `Content-Length`
  is checked before any byte is read, and a missing or false length is caught by a running count.
  The time cap is the webhook sender's (10 s). One helper does this for the index and, later, the zip.
- **When.** On the daily cron run only, right after the upkeep, at most once per UTC day: the
  day is marked in R2 (`_plumblog/package-updates/day.json`) with a conditional put before the check, as
  the update counter's mark is, so a restart or two isolates racing never check twice, and a failed
  check waits for tomorrow. Never while anonymity mode is on (the request would tell a publisher
  this site exists): one log line, no mark.
- **Cost.** At most 8 ids a day, those checked longest ago first (so a site with more themes
  rotates), and at most 16 subrequests in all (`package_updates::MAX_CALLS`): 6 fixed calls (the
  anonymity setting, the day mark's read and write, the installed list, the cache read and write)
  and per id the document read and one to four fetches. A run with fewer than 8 spare calls skips
  the job without marking the day. It runs before the pre-render, not after it: the pre-render
  takes every call it is left and repeats every 10 minutes, where this runs once a day. Test
  builds count it as `package_updates.daily`, held to counted <= budgeted by a worker test.
- **Result.** R2 `_plumblog/package-updates/cache.json`: `{checked_at, packages: {<id>: {from, checked_at,
  update: {version, url, sha256, size, changelog} | null, error: <code> | null}}}`. An id keeps
  its entry until it is checked again or uninstalled. Codes: `index_json`, `index_id`,
  `index_versions`, `index_too_many`, `url_<reason>`, `redirects`, `no_location`, `status_<n>`,
  `too_big`, `timeout`, `network`.
- **Where it lives.** `_plumblog/package-updates/` (`day.json`, `cache.json`), beside the release cache's `_plumblog/update/`: internal state, not the package store `packages/`, which backup carries and the cron-sweep test guards. Backup lists `packages/` and the media sweeps `media/`, so neither touches it; it is rebuilt by the next check.
- **Tests.** Offers: `crates/model/tests/package-index-cases.json`; documents:
  `package-index-docs.json`; the address and redirect rules in `package_updates/fetch.rs`;
  the whole run against a local stand-in in `tools/worker-test/package-updates.test.mjs`. A test
  build moves each checked address onto `PLUMBLOG_TEST_PACKAGE_BASE` after the rules ran on the
  published address; a release build reads no variable.

**Rules for the install step (decided here, built in the next PR, not by this check).**
- Never a downgrade: only `pick`'s strictly newer offer is installed, and `min_from` is honoured.
- Auto-update touches only a package pinned to a signed key whose update is signed by that key;
  a manual update of an unsigned package asks first, like an unsigned switch. Auto-update is off by default.
- The zip is fetched with the helper above (every hop checked, `Content-Length` first, size and time caps).
- CPU of install plus a smoke render is measured on a throwaway site; if it nears the budget, the
  smoke render becomes a separate "pending check" step.
- A theme that fails its smoke render after activation reverts by itself and the admin shows a notice.
