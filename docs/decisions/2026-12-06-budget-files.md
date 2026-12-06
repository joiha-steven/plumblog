# Size-cap growth goes in one file per PR

Date: 2026-12-06.

Problem: each gzip cap was one `X_BUDGET=<n>` line, and almost every admin PR bumped the same lines
("measured + 3"). When one PR merged, every other open PR went DIRTY, had to merge main, re-measure
and re-run CI (10-15 minutes), several times over.

Decision: the base numbers stay in `scripts/admin-build` and `scripts/check`. A PR that grows a cap adds
`budgets/<YYYY-MM-DD>-<slug>.txt` with a `# why:` line and `<key> <bytes>` lines. The effective cap is
the base plus every file's value for that key (`scripts/budget`; tested by `scripts/budget-test`, which
`scripts/check` runs). Malformed files fail the check with the file and line. Same idea as this folder:
one file per change, so git never conflicts.

Folding: the PM may occasionally add every file's values into the base numbers, delete the files and
commit that as one PR. Effective caps do not change.
