---
name: cloudflare-free-drill
description: Timings to expect and the upgrade and cron drills on real Cloudflare (issue #651 style). Use before a release when a change touches setup, deploy, restore, migrations or cron.
---

# Real Cloudflare drills

Site creation, theme push, restore, the tail and teardown are in skill `throwaway-site`; read it
first. Use one `plumblog-drill-<topic>` site per drill. Export the token from the owner's secret
store in each shell.

`blog deploy` reads the plan from its own upload (`Cloudflare plan: free` or `paid`, decision
2026-12-14-plan-probe); put that line beside every result.
A `limits.cpu_ms` patch on a version did not stop a 177 ms cold request, so it does not emulate Free.

## Timings seen (2026-12-10, main 21faa1ca, APAC)

`blog setup` 28 s; first `blog deploy` 57 s; theme push 16 s; theme rollback 9 s; later deploy
25 s; `blog rollback` 6 s; restore of 46 tables / 54 rows 8 s. Warm requests 3 ms cpuTime; the
first request to a new version 83-177 ms. Summarize a tail with `scripts/drill-tail-summary`.

## Timings on a proven Free account (2026-12-30, main 582fabdf, APAC, small site)

| Step | Seconds |
|---|---|
| v0.1.1 `setup` / first `deploy` | 18 / 31 |
| upgrade to main with `--export` (migrations 0032-0055) | 56 |
| main `setup` / first `deploy` | 34 / 41 |
| `backup`; `restore`; `restore --media` (5 files) | 10; 12; 15 |
| admin update 0.1.3 to 0.1.4, 33 requests | 99 |

| cpuTime, ms | Seen |
|---|---|
| stored page | 1-6 |
| render, wasm already loaded | 5-17 |
| render on a cold isolate (33 hits of 40 ms or more) | 41-141 |
| cron with work: publish, webhook, pre-render (4 runs) | 37-138 |
| cron idle | 1-3 |
| admin update steps; `upload_version` | 7-93; 134 |

All 436 requests and cron runs were `success` in Workers analytics: no `exceededCpu`, no 1102, also in a
burst of 200 uncached 404 pages, 8 at a time. So 10 ms is not a hard cut, but it is enforced under heavy
load: see `docs/decisions/2026-12-08-upload-cpu-free-plan.md` (large uploads, 503). Not tried: a big
site, or heavy load for longer than a few seconds.

## Upgrade (about 2 min)

Download the last release's `blog` and bundle with `gh release download`, check both against
`tools/worker-test/fixtures/upgrade/releases.json`, then set up with the old CLI
(`blog setup`, `blog deploy --bundle <old bundle>`) and upgrade with this tree's
`$B deploy --bundle $S/bundle --export` (30 s for 0.1.1 to main: migrations 0032-0042, 233 files).
Check the version header, a page hash before and after, and the "Cron trigger set" line.
Seed content without Turnstile: `INSERT` an owner row into the drill's D1 (no password), then
`blog token create --scope owner` and the HTTP API with the fixtures of
`tools/worker-test/fixtures/upgrade/site.json`; comments go in by SQL. Before the upgrade and after,
save every table's rows, each URL's status, title and article text, and the media hashes.
Trap: for about a minute after a deploy some requests still reach the version before it. After a first
deploy that is setup's placeholder, a 503 with no body and no tail event: retry, it is not a CPU kill.

## Cron

`blog deploy` sets `*/10 * * * *`; the first run came about 14 min after deploy. Wait in a
bounded loop on `tail.jsonl`, then `scripts/drill-tail-summary tail.jsonl`: outcome, `cpuTime`, the
`job.run` lines and `job.subrequests counted=.. budgeted=..` where logged.

For runs with work, schedule posts on the next 10-minute marks and add a `post.published` webhook. The
tail drops events: count outcomes with the GraphQL dataset `workersInvocationsAdaptive`, by `status`.

## Admin update

Set up with an older release's CLI and bundle, `INSERT` a `sessions` row (sha256 of a random token) for
the owner, turn on `admin_updates`, then loop as `web/admin/src/update/run.ts` does. No sign-in needed.

## Record and clean up

Per drill: steps, result, seconds, limits hit. Run `scripts/drill-teardown`; it must print `gone:`
for the Worker, D1, R2 bucket and Turnstile widget (any `LEFT:` means rerun). Then list the
account's Workers, D1 and R2 through the API to see the drill's names are gone and the demo and
other sessions' sites remain, and `rm -rf` the site folders.
