---
name: land-pr
description: Get a plumblog change from a branch to merged on main under branch protection - commit through the pre-commit check, open the PR, get the required "check" green, merge main in on conflicts, handle a worker-test cap hit, and clean up after merge. Use for every PR.
---

# Land a PR

Generic method (branch in its own worktree, commit through the hook, push and open the PR, read
CI, merge main on conflict and never rebase, time-cap triage, clean up after merge): skill
`joiha-core:delegate-to-agents`, `references/landing-prs.md`. This file adds plumblog's specifics.

`main` is protected: the statuses `check` and `fresh` are required (admins too); force-push,
deletion and direct pushes are blocked. The main session merges.

## 2. Commit: the pre-commit hook runs the fast check

- A change an owner would notice adds one new file `changes/<group>/YYYY-MM-DD-<slug>.md`
  (rules atop `CHANGELOG.md`, which no PR edits).
- `scripts/check` sets `core.hooksPath=scripts/hooks`; `scripts/hooks/pre-commit` runs
  `scripts/check --fast`: text and path rules always; on code also `cargo fmt`, locale keys when
  locales changed, clippy plus tests of only the touched crates (the Worker crate: wasm clippy
  only). It prints `check: fast mode (full suite runs in CI)` and what it skipped. `--fast` is
  rejected in CI.
- Never the full `scripts/check` or the whole `scripts/worker-test` locally; one Worker test:
  `scripts/worker-test --only=<file>.test.mjs`.
- The machine-wide lock is `/tmp/plumblog-check.lock` (`scripts/check-lock`):
  `check: waiting for another scripts/check (pid N)` is normal; a dead holder is taken over by
  itself (`taking over a stale lock`).
- A local check fails on code your branch does not have: worktrees share one Cargo target dir, and
  Cargo reused another branch's build. `touch` a source file of the crate that defines the unknown
  item, often a dependency of the crate that failed (`plumblog-model`, not the Worker), then rerun (#872).

## 3. After `gh pr create`

Tell the app: `ccd_pr get_status`, then `bind_pr <url>` if it is not shown. Don't poll CI.

## 4. CI: what "check" means

`.github/workflows/check.yml` runs these jobs:

| job | runs | typical |
|---|---|---|
| `check shard 1/7` | all of `scripts/check` (no Worker test file: its build is skipped), then `scripts/perf` | ~15 min |
| `check shard 2/7` to `7/7` | each builds and runs a sixth of the Worker test files, balanced on measured time | ~10 min |
| `admin in WebKit` | `scripts/webkit-smoke`: the admin in Safari's engine | minutes |
| `dependency audit` | `scripts/deps-audit pr`: licenses, bans, sources; advisories when a manifest or lockfile changed | ~30 s |
| `check` | the required status; passes only if every shard, the WebKit job and the dependency audit passed | seconds |

- A rerun re-tests its run's old merge commit (#498, #501). `fresh` (required) re-runs the text
  rules on the PR merged with main's tip: red = merge main.
- No merge queue. `main` itself red: open one PR titled `Main red: <what>` at once and tell the PM
  (`docs/decisions/2026-12-09-merge-queue.md`).
- `dependency audit` red: `NOT CHECKED` = network, rerun that job; an advisory or license finding
  = bump, or an entry with its why in `deny.toml` or `tools/audit-allow.json`.
- Logs: `gh run view <run-id> --job <job-id> --log`; each shard ends its timing table in a totals
  line (`grep "worker-test:"`). Known flakes, with counts: `scripts/ci-flakes.mjs`.

## 6. worker-test hit its cap

`worker-test: FAIL: no test file finished in 420 s` or `run exceeded 1080 s` (1800 s for a whole
local run), then `waiting for: <file> (running N s)`: a bound of `tools/worker-test/run.mjs` cut
the run; the `AbortError` that follows is the cut itself. The per-test timer is `harness.mjs`.
Compare the timing table with a green run on main (the totals line above).

If the suite really outgrew the cap or the 600 s shard budget (`shards.test.mjs`): rebalance with
`node tools/worker-test/rebalance.mjs --run <id>` (the only writer of `shards.json`, the PM's job;
shard 1 none), or speed the slow files up. A new `*.test.mjs` needs no `shards.json`
entry (it runs on the lightest test shard); feature PRs never edit it.

## 6b. Size caps: line = growth against main

CI's "Growth against main" step (shard 1) prints each key that grew (main, this PR, growth), then one
block of lines. Put it in this PR's one `budgets/<YYYY-MM-DD>-<slug>.txt` under its `# why:` line
(growth + 3), cap room or not: room hides growth the next PR pays for (#632). Never edit the base.
"main unknown" means only the cap gates; `chunk`, `theme-css` show only the largest.
- A cap failure prints its own line too (`scripts/budget --over`); use the larger. One run prints
  every key over its cap (`scripts/budget --gate`), so add all the lines in one push. Main moved:
  merge main, push, read the new block (CI's numbers, never a local build's).
