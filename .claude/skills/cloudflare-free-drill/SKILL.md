---
name: cloudflare-free-drill
description: Timings to expect and the upgrade and cron drills on real Cloudflare (issue #651 style). Use before a release when a change touches setup, deploy, restore, migrations or cron.
---

# Real Cloudflare drills

Site creation, theme push, restore, the tail and teardown are in skill `throwaway-site`; read it
first. Use one `plumblog-drill-<topic>` site per drill. Export the token from the owner's secret
store in each shell.

The token cannot read billing, so the plan is not detected: `blog deploy` says "uses the free
limits" and sets the Free rate limiter. Label every result "plan unverified" unless you know it.
A `limits.cpu_ms` patch on a version did not stop a 177 ms cold request, so it does not emulate Free.

## Timings seen (2026-12-10, main 21faa1ca, APAC)

`blog setup` 28 s; first `blog deploy` 57 s; theme push 16 s; theme rollback 9 s; later deploy
25 s; `blog rollback` 6 s; restore of 46 tables / 54 rows 8 s. Warm requests 3 ms cpuTime; the
first request to a new version 83-177 ms. Summarize a tail with `scripts/drill-tail-summary`.

## Upgrade (about 2 min)

Download the last release's `blog` and bundle with `gh release download`, check both against
`tools/worker-test/fixtures/upgrade/releases.json`, then set up with the old CLI
(`blog setup`, `blog deploy --bundle <old bundle>`) and upgrade with this tree's
`$B deploy --bundle $S/bundle --export` (30 s for 0.1.1 to main: migrations 0032-0042, 233 files).
Check the version header, a page hash before and after, and the "Cron trigger set" line.
Content is not seeded: the sample blog's owner sign-up needs a real Turnstile token.

## Cron

`blog deploy` sets `*/10 * * * *`; the first run came about 14 min after deploy. Wait in a
bounded loop on `tail.jsonl`, then `scripts/drill-tail-summary tail.jsonl`: outcome, `cpuTime`, the
`job.run` lines and `job.subrequests counted=.. budgeted=..` where logged.

## Record and clean up

Per drill: steps, result, seconds, limits hit. Run `scripts/drill-teardown`; it must print `gone:`
for the Worker, D1, R2 bucket and Turnstile widget (any `LEFT:` means rerun). Then list the
account's Workers, D1 and R2 through the API to see the drill's names are gone and the demo and
other sessions' sites remain, and `rm -rf` the site folders.
