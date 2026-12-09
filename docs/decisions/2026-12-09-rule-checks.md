# Rule checks from the 2026-12-09 rules audit

Context: the last 80 merged PRs repeated the same mistakes. About 25 fixup commits raised a size
budget to a guessed or stale number (#572, #577, #578, #580, #582, #548). A guide-only commit ran
no guide test locally, so a guide without a real `blog` command failed only in CI. Two rules in
AGENTS.md had no check.

Decision:
- Every size-cap failure (`scripts/check`, `scripts/admin-build`, the spring CSS test) prints the
  key and the exact `budgets/` lines to add: a `# why:` template and `<key> <growth + 3>`
  (`scripts/budget --over`). Several chunks over the per-chunk cap get one line, sized by the
  largest. The number to use is the one CI measured on a merge with current main.
- `scripts/check --fast` runs the `blog` guide tests when `guides/` changed.
- `scripts/check` refuses an external workspace dependency without a `# why` comment on the
  line directly above it.
- `scripts/check` refuses English text in `web/admin/src/*.ts` when it is: assigned to an element
  (`.textContent = "Save"`), set as an attribute (`setAttribute`, an `h()` attribute object,
  `title="..."` in an HTML string), written between tags (`>Save</`), or a capitalized phrase as
  a ternary branch or object value. Known gaps: text under three letters or not a word (#576's
  "+N"), a lowercase word alone, a string built from pieces, and anything outside the admin
  (the Worker's Rust, theme templates). Comments, mock data, generated tables and tests are exempt.
