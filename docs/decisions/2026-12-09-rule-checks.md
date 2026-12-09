# Rule checks from the 2026-12-09 rules audit

Context: the last 80 merged PRs repeated the same mistakes. About 25 fixup commits raised a size
budget to a guessed or stale number (#572, #577, #578, #580, #582, #548). A guide-only commit ran
no guide test locally, so a guide without a real `blog` command failed only in CI. Two rules in
AGENTS.md had no check.

Decision:
- Every size-cap failure (`scripts/check`, `scripts/admin-build`, the spring CSS test) prints the
  key and the exact `budgets/` line to add, growth + 3 (`scripts/budget --over`). The number to
  use is the one CI measured on a merge with current main.
- `scripts/check --fast` runs the `blog` guide tests when `guides/` changed.
- `scripts/check` refuses a workspace dependency with no `# why` comment directly above it.
- `scripts/check` refuses English text in the admin's UI code (assigned to an element, set as an
  attribute, or between tags in an HTML string); mock data and tests are exempt.
