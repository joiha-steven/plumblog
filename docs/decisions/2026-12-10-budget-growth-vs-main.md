# Budget lines are sized to growth against main (2026-12-10, issue #632)

`scripts/budget --over` measured a PR against the cap. Room under the cap hid real growth: #607 grew
1,211 B against main but showed +57 over the cap, then main filled its room and the PR paid again.

Decision: every measuring step records `key size` (`scripts/budget --record`, `target/budget-sizes.txt`).
Each check run uploads the file as artifact `budget-sizes`. On a pull request, `scripts/budget-vs-main`
downloads the artifact of the run for the first parent of the merge commit (the main this PR was
tested with; else the latest green main run, and it says which) and `scripts/budget --growth`
prints only the keys that grew or lack a main number, plus one block of lines (growth + 3). Advisory:
the caps stay the only gate, so missing numbers never fail a PR and no cap is weakened. Base numbers
and the one-file-per-PR rule in `budgets/` are unchanged.
