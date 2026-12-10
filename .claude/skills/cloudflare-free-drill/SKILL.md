---
name: cloudflare-free-drill
description: The four real-Cloudflare drills (fresh install + theme + deploy + rollback, restore, upgrade from the last release, cron) with exact commands, timings to expect and what to record. Use for issue #651 style checks and before a release when a change touches setup, deploy, restore, migrations or cron.
---

# Real Cloudflare drills

Mechanics (names, teardown, never the demo, tail) are in skill `throwaway-site`; read it first.
Run each drill on its own `plumblog-drill-<topic>` site and tear it down at the end.

Credentials: `set -a; . <the owner's .env>; set +a; export CLOUDFLARE_ACCOUNT_ID=<id>` in each
shell. The wrangler OAuth login lacks R2/Turnstile scopes, so `blog setup` needs the API token.
The token cannot read billing, so the plan is not detected: `blog deploy` says "uses the free
limits" and sets the Free rate limiter. Label every result "plan unverified" unless you know it.
A `limits.cpu_ms` patch on a version did not stop a 177 ms cold request, so it does not emulate Free.

## 1. Install, theme, deploy, rollback (~4 min)

```sh
B=<repo>/target/release/blog; S=<scratch>
$B setup --name plumblog-drill-<t> --lang en > setup.log 2>&1      # 28 s
$B deploy --bundle $S/bundle > deploy.log 2>&1                      # 57 s, smoke check passes
wrangler tail plumblog-drill-<t> --format json > tail.jsonl &       # summarize: scripts/drill-tail-summary
$B theme new demo-theme; $B theme check demo-theme
$B theme push demo-theme --bundle $S/bundle                         # 16 s; page carries the edited accent
$B theme rollback                                                   # 9 s; accent gone from the page
$B deploy --bundle $S/bundle --export; $B rollback                  # 25 s + 6 s; healthz 200 on the old version
```

Look for: `theme.pushed_loaded` in the tail and the accent in the page; the version id after each step.

## 2. Restore (~10 s)

```sh
$B restore backups/<file>.sql --yes --bundle $S/bundle              # 8 s for 46 tables, 54 rows
```

Compare `curl <site>/ | tr -d '\n' | grep -o '<main.*</main>' | shasum` before and after, and the
"Checked: all N tables hold at least the M rows" line. Do not drop tables by hand on the site:
that makes restore refuse ("already has tables").

## 3. Upgrade (~2 min)

Download the last release's `blog` and bundle with `gh release download`, check both against
`tools/worker-test/fixtures/upgrade/releases.json`, then set up with the old CLI
(`blog setup`, `blog deploy --bundle <old bundle>`) and upgrade with this tree's
`$B deploy --bundle $S/bundle --export` (30 s for 0.1.1 to main: migrations 0032-0042, 233 files).
Check version header, page hash and the "Cron trigger set" line.
Content is not seeded: the sample blog's owner sign-up needs a real Turnstile token. Seed by hand
in the browser if content matters.

## 4. Cron

`blog deploy` sets `*/10 * * * *`; the first run came about 14 min after deploy. Wait in a
bounded loop on `tail.jsonl`, then `scripts/drill-tail-summary tail.jsonl`: outcome, `cpuTime`, the
`job.run` lines and `job.subrequests counted=.. budgeted=..` where logged.

## Record and clean up

Per drill: steps, result, seconds, limits hit. Teardown with `scripts/drill-teardown`, then check
`workers/scripts`, `d1/database` and `r2/buckets` through the API list the drill names are gone
(and the demo and other sessions' sites are still there), then `rm -rf` the site folders.
