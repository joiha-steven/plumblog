# `fresh`: every open PR re-checked against main's tip

#498 and #501 each passed `check`, then broke main together: each added a line to
`guides/theme.md`, and the pair went over its 60-line cap. A `check` run tests the PR merged with
main as it was when the run started, and a rerun reuses that merge, so it never saw the other PR.
GitHub's merge queue would re-test at merge time, but it needs an organization-owned repository,
and "require branches to be up to date" reruns the full suite for every PR after every merge.

`.github/workflows/fresh.yml` runs `scripts/fresh-check` for each open PR on every push to main,
and for a PR on its own pushes. It merges the PR head with main's tip (`git merge-tree`, no
checkout of the PR), runs `scripts/check --text` there (the text and path rules: doc caps, code
length, changelog fragments, paths; about 20 s, no build) and posts the commit status `fresh` on
the PR head. Size budgets need a build, so for them the PM merges main before approving when main
moved (skills `land-pr`, `pm-review`). Whether `fresh` becomes a required status is the owner's
call once it has run green for a day.
