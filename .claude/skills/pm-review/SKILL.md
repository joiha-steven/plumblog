---
name: pm-review
description: How the PM session reviews and approves a sub-session's PR - independent read-only review, shot zoom, CI triage, approval by head SHA with auto-merge, and closing the session. Use for every PR a sub-session sends for approval.
---

# PM review of a sub-session PR

Generic method (pin the head, independent reviewer, evidence, decide, approve by head SHA, CI red
after approval, merge-queue ejects, after merge): skill `joiha-core:delegate-to-agents`,
`references/review-and-approve.md`. Follow it step by step; this file adds only plumblog's specifics.

## Plumblog specifics, by step

- **Review (2).** Add plumblog's failure classes to the reviewer's checks: IME, quadratic SQL,
  locale keys in every language. For SQL or migrations the reviewer measures with skill
  `migration-drill` (step 4); it does not read and guess.
- **Evidence (3).** UI: follow skill `ui-review` and zoom every 320 and 375 crop. Shots live in
  the shared notes folder; if they are missing, ask for them.
- **Decide (4).** Main moved: ask for a merge of main only on a conflict or a red `fresh`. There is
  no merge queue (`docs/decisions/2026-12-09-merge-queue.md`); `main` red gets one `Main red: <what>` PR.
  Approve with `gh pr merge <n> --auto --merge --match-head-commit <full sha>`.
- **CI red (5).** Read failures with `gh run view <id> --log-failed | grep -E 'not ok|aborted|FAIL'`.
  A worker-test cap hit or a known flake: skill `land-pr`, sections 4 and 6
  (`scripts/ci-flakes.mjs` lists the known flakes).
- **After merge (6).** The worktree's own `target/` scratch is deleted; remove the worktree by
  exact path with skill `free-disk`. Tell the owner what changed for him, with the PR link.
