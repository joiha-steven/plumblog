---
name: land-pr
description: Get a plumblog change from a branch to merged on main under branch protection - commit through the pre-commit check, open the PR, get the required "check" green, merge main in on conflicts, handle a worker-test cap hit, and clean up after merge. Use for every PR.
---

# Land a PR

`main` is protected:
- the statuses `check` and `fresh` are required, and they apply to admins too;
- force-push, deletion and direct pushes are blocked.

Everything lands through a PR whose `check` and `fresh` are green. The main session merges. Never use
`--no-verify`, `push -f`/`--force-with-lease`, `rebase` on a pushed branch, or a bare `git stash`.

## 1. Branch

One change per PR, on a fresh branch off main, in its own worktree:

```sh
git fetch -q origin
git worktree add -b claude/<topic> .claude/worktrees/<session>-<topic> origin/main
```

## 2. Commit: the pre-commit hook runs the fast check

A change an owner would notice adds its release note as one new file, `changes/<group>/YYYY-MM-DD-<slug>.md`
(rules atop `CHANGELOG.md`, never edited by a PR). `scripts/check` sets `core.hooksPath=scripts/hooks`, and `scripts/hooks/pre-commit` runs
`scripts/check --fast`: the text and path rules always; on a code change also `cargo fmt`, locale
keys when locales changed, and clippy plus tests of only the crates touched (the Worker crate:
wasm clippy only). It prints `check: fast mode (full suite runs in CI)` and what it skipped (perf,
wasm build and size budgets, admin build, node tests, Worker tests). CI runs the full suite on the
PR, so commit, push, then read CI (step 4). Do not run the full `scripts/check` or the whole
`scripts/worker-test` locally; to chase one Worker test, `scripts/worker-test --only=<file>.test.mjs`.

The check takes a machine-wide lock (`/tmp/plumblog-check.lock`, `scripts/check-lock`), so parallel
sessions queue instead of slowing each other:
- `check: waiting for another scripts/check (pid N)` is normal; wait.
- A dead holder is taken over by itself (`taking over a stale lock`). Never delete the lock by hand, and never kill another session's check.

A red check blocks the commit. Fix the cause in the same branch. If a rule is wrong, change it
in the same commit and say why (AGENTS.md). Never weaken a check; `--fast` is rejected in CI.

## 3. Push and open the PR

```sh
git push -u origin claude/<topic>
gh pr create --title "<what changed>" --body-file <file>   # body: what, why, evidence; "Closes #N"
```

Then tell the app about it: `ccd_pr get_status`, then `bind_pr <url>` if it is not shown.
Don't poll CI: Auto-fix and the main session watch it.

## 4. CI: what "check" means

`.github/workflows/check.yml` runs these jobs:

| job | runs | typical |
|---|---|---|
| `check shard 1/10` | all of `scripts/check` (no Worker test file: its build is skipped), then `scripts/perf` | ~15 min |
| `check shard 2/10` to `10/10` | each builds and runs a ninth of the Worker test files, balanced on measured time | ~10 min |
| `admin in WebKit` | `scripts/webkit-smoke`: the admin in Safari's engine | minutes |
| `dependency audit` | `scripts/deps-audit pr`: licenses, bans, sources; advisories when a manifest or lockfile changed | ~30 s |
| `check` | the required status; passes only if every shard, the WebKit job and the dependency audit passed | seconds |

- A new push cancels the PR's older run.
- A rerun re-tests its run's old merge commit (#498, #501): rerun only if main has not moved; else merge main and push.
- `fresh` (required too) re-runs the text rules on the PR merged with main's tip as main moves: red = merge main.
- Merge queue (when its ruleset exists, docs/decisions/2026-12-09-merge-queue.md): once `check` is green, `gh pr merge --auto`
  queues the PR and the queue re-runs `check` on it plus the PRs ahead; no merging main (conflicts aside). A rejected PR
  leaves the queue: read `gh run list --event merge_group`, fix, push; the PM re-approves. A failure in another PR's test is a clash: tell the PM. Strict, no queue: `gh pr update-branch <n>`, then `git pull` before the next push.
- `dependency audit` red: `NOT CHECKED` = network, rerun that job; an advisory or license finding = bump, or an entry with its why (`deny.toml`, `tools/audit-allow.json`).
- Logs: `gh run view <run-id> --job <job-id> --log`; each shard ends its timing table in a totals line (`grep "worker-test:"`).

A failure unrelated to the change (a flake also seen on main): `gh run rerun <run-id> --failed`. Say so on the PR, and open or update an issue for the flake (`scripts/ci-flakes.mjs` lists the known ones, with counts). Never rerun until green without saying so.

## 5. Merge conflict

Merge main in. Never rebase:

```sh
git fetch -q origin && git merge origin/main
git add <resolved files> && git commit --no-edit   # the hook runs the fast check
git push
```

For a conflict in code, resolve it by reading both sides. If tests change meaning, say so on the PR.

## 6. worker-test hit its cap

`worker-test: FAIL: no test file finished in 420 s` or `run exceeded 1080 s` (1800 s for a whole local run), then
`waiting for: <file> (running N s)`: a bound of `tools/worker-test/run.mjs` cut the run. The bounds are hang
guards, not speed gates; the `AbortError` that follows is the cut itself.

1. A single stuck test is normally named sooner by the per-test timer (`harness.mjs`). Look for that first.
2. Compare the timing table with a recent green run on main (the totals line above):
   - One file much slower -> that file or your change made it slow. Fix it.
   - Everything slower -> the runner was slow. Rerun the failed jobs once.
3. If the suite really outgrew the cap or the 600 s shard budget (`shards.test.mjs`):
   - rebalance from a green run's timing tables: `node tools/worker-test/rebalance.mjs --run <id>` (the only writer of `shards.json`, the PM's job; shard 1 none), or
   - speed the slow files up (issue #168).

   Never raise a bound without the timing table in the PR. A new `*.test.mjs` needs no `shards.json` entry (it runs on the lightest test shard); feature PRs never edit it.
## 6b. Size caps: line = growth against main
CI's "Growth against main" step (shard 1) prints each key that grew (main, this PR, growth), then one
block of lines. Put it in this PR's one `budgets/<YYYY-MM-DD>-<slug>.txt` under its `# why:` line
(growth + 3), cap room or not: room hides growth the next PR pays for (#632). Never edit the base.
"main unknown" means only the cap gates; `chunk`, `theme-css` show only the largest.
- A cap failure prints its own line too (`scripts/budget --over`); use the larger. One run prints every key over its cap (`scripts/budget --gate`), so add all the lines in one push. Main moved: merge
  main, push, read the new block (CI's numbers, never a local build's).

## 7. After merge: clean up

```sh
gh pr view <n> --json state -q .state              # MERGED
git worktree remove .claude/worktrees/<session>-<topic>
git branch -D claude/<topic>
git push origin --delete claude/<topic>            # the remote branch is not removed automatically
```

Leave other sessions' worktrees and branches alone.
