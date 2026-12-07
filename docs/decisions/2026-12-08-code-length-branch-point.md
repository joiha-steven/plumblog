# Code-length raises are judged at the branch point

A raise (an entry above main's number, which needs a `# why:` line) was judged against main's tip.
A PR that branched before main lowered a line, and never touched it, then failed as if it had
raised it (#494, `spring.js arrow: listed 280, above main's 258`) until it merged main again: the
churn the daily batch (`2026-12-07-code-length-list-batch`) was meant to end.

`scripts/check-code-length` now compares with main's list at `git merge-base HEAD origin/main`. A
line this PR did not change equals that list, so only the PR's own raises need a reason. CI checks
out the PR merge commit with its parents (`fetch-depth: 2`) and `scripts/check` fetches 200 commits
of main, so the branch point is found; with no common ancestor the check fails in CI (a note
locally), as it does without `origin/main`.
