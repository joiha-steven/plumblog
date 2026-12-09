---
name: pm-review
description: How the PM session reviews and approves a sub-session's PR - independent read-only review, shot zoom, CI triage, approval by head SHA with auto-merge, and closing the session. Use for every PR a sub-session sends for approval.
---

# PM review of a sub-session PR

The PM never approves on a session's own report. A report is a claim; the review, the shots
and the numbers are the evidence.

## 1. Pin the head

`git fetch origin`, then `gh pr view <n> --json headRefOid,mergeStateStatus`. Review that SHA.
If the session pushes again, the review restarts on the new head (the delta can be reviewed
with `git diff <old> <new>`).

## 2. Independent review

Spawn a read-only reviewer with no stake in the change: fetch, `git diff origin/main...<sha>`,
`gh pr view`. No checkout, stash, kills or builds. Its brief:
- what the PR claims to do, in two lines;
- 4-7 numbered checks aimed at how this kind of change fails (data loss, duplicates,
  permissions, injection, IME, quadratic SQL, no-JS, reduced motion, locale keys);
- "file:line plus a concrete scenario for each; report only real defects; 'no blocker' if none".

For SQL or migrations, the reviewer measures (skill `migration-drill`, step 4). It doesn't read
and guess.

## 3. Evidence

- UI: open the shots yourself and follow skill `ui-review` (zoom every 320/375 crop). If shots
  are missing from the shared notes folder, ask for them; don't approve without seeing them.
- Data: the drill table. Bug fix: the red-first proof. Perf: before and after numbers.
- Test edits: every changed assertion is justified by a requirement change, in the PR body.

## 4. Decide

- Blocker: send it back with file:line, the scenario and what proves the fix. Hold.
- Should-fix the owner would see or that is in the same bug class: fix in this PR.
- Real but out of scope: open an issue with the details and approve.
- Before approving: if main moved after the green run started (`git log -1 --format=%cI origin/main`
  newer than the run's `createdAt`), the session merges main and pushes; a rerun keeps the old merge.
  A push that is only that merge needs no re-review when `git merge-tree --write-tree <parents>`
  equals `git rev-parse <merge>^{tree}` (a clean merge, nothing edited in it).
- Approve:
  `gh pr merge <n> --auto --merge --match-head-commit <full sha>`
  Tell the session "approved at <sha>, push nothing". With the merge queue on (`gh api repos/joiha-steven/plumblog/rulesets`
  lists it) this enters the queue once `check` is green, and the main-moved step above is skipped: the queue
  tests the tree that lands. Strict protection without a queue: if the PR goes BEHIND, the session runs
  `gh pr update-branch <n>` and you re-approve its new head (the merge-only rule above applies).

## 5. CI red after approval

Read the failed job (`gh run view <id> --log-failed | grep -E 'not ok|aborted|FAIL'`).
- A cap hit or a known flake with no failing assertion: `gh run rerun <id> --failed`, and track
  it in its issue (skill `land-pr`, sections 4 and 6).
- A real failure: back to the session. Never rerun until green without a reason.

A PR the queue ejects (`gh run list --event merge_group`): read the failed run first. Its own test: back
to the session. Another PR's test or a clash of two PRs: the fix goes to the PR that entered the queue later of the two (the
one the run was testing); the other stays queued; and open a "main red" PR at once if main itself is red. A flake: rerun the failed jobs, say so.

## 6. After merge

- The session's task is done when its PRs are merged and it has nothing else queued. Check
  that its worktree is clean with nothing unpushed and `target/` deleted. Archive the session,
  then remove its worktree by exact path once HEAD is on origin/main (skill `free-disk`).
- Tell the owner in plain words what changed for him, with the PR link.
