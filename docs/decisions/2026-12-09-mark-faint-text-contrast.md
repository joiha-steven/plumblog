# Faded Markdown marks meet 4.5:1 (2026-12-09)

**Decision.** `--mark-faint` (the marks on lines away from the caret, decision 2026-12-02-editor-fade-marks)
is text people read and type, so it meets WCAG AA 4.5:1 like any text, on the editor's surfaces (paper, bg,
field, code-bg), in both themes: light #726e68 (4.52-5.07:1), dark #938f88 (4.52-5.46:1).
`scripts/check-admin-contrast` holds 4.5 for it; the 3:1 exemption is gone.

**Why.** The writing audit's axe run flagged every editor shot (`color-contrast`, serious): #8a8680 was
3.23-3.62:1 light, #7a766f 3.22-3.89:1 dark. The owner wants no exceptions for text.

**Cost.** The fade is now small: lit marks (`--mark`) are 5.37:1 light and 5.95:1 dark on paper, faint ones
5.07 and 4.99. Both stay far quieter than body text (17:1). Making the fade larger again would mean darker lit
marks, which also colour the title placeholder; left for a separate call.
