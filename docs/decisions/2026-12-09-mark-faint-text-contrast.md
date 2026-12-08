# Faded Markdown marks meet 4.5:1 (2026-12-09)

**Decision.** `--mark-faint` (the marks on lines away from the caret, decision 2026-12-02-editor-fade-marks)
is text people read and type, so it meets WCAG AA 4.5:1 like any text, on the editor's surfaces (paper, bg,
field, code-bg), in both themes: light #726e68 (4.52-5.07:1), dark #938f88 (4.52-5.46:1).
`scripts/check-admin-contrast` holds 4.5 for it; the 3:1 exemption is gone.

**Why.** The writing audit's axe run flagged every editor shot (`color-contrast`, serious): #8a8680 was
3.23-3.62:1 light, #7a766f 3.22-3.89:1 dark. The owner wants no exceptions for text.

**A visible step.** At 4.5:1 the faint marks sat next to lit ones at 5.4:1: no fade anyone could see. Lit
marks (`--mark`) are now about 7:1 on the paper (light #5a5751 7.20:1, dark #b0aba3 7.04:1), faint ones 5.07 and
4.99. The editor's empty title and body hints had shared `--mark`; they get their own `--placeholder` (the old
values: light #6e6a64 5.37:1, dark #a19d96 5.95:1), so darker marks do not make a hint read as typed text.
`scripts/check-admin-contrast` holds 4.5 for `--placeholder` on every surface and 7 for `--mark` on the paper.
