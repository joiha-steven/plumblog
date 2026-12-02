# Editor: Markdown marks fade off the caret's lines

Date: 2026-12-02. Section: docs/ARCHITECTURE.md, Admin and editor.

**Decision.** Marks (`#`, `**`, `_`, `` ` ``, `~~`, `==`, `++`, `>`, `[!NOTE]`, link brackets,
URLs, table pipes) take `--mark-faint` on every line that holds neither the caret nor part of a
selection. On those lines they keep `--mark`. The change is colour only.

**Why.**
- The audit found every mark shown at full strength on every line. Obsidian, Typora and Bear hide
  or fade them away from the caret.
- Fade, not hide:
  - hiding changes line widths, so text jumps sideways as the caret moves;
  - table columns (padded in the code font) would no longer line up;
  - it needs widget and cursor-motion work that IME input methods are sensitive to.
  Colour only keeps every glyph where it was; the worker test checks a pipe's position.
- The lit lines come from the selection, not from focus. When focus goes to the title, the find
  bar or another window, the last caret lines stay lit, so a window switch never flickers.
- Faint never sits where it would be hard to find:
  - selected lines are lit;
  - marks inside a `==highlight==` or a find match keep the ink colour, as highlights already did.
  So `--mark-faint` needs 3:1 only on the editor's own surfaces (paper, bg, field, code-bg; quotes
  sit on paper). `scripts/check-admin-contrast` holds that in both themes: light #8a8680
  (3.23-3.62:1), dark #7a766f (3.22-3.89:1). Meeting 3:1 on the highlight tints too would have
  left a fade too weak to notice (dark 5.95 to 5.12:1 on paper).
- Cost: one class on the selection's lines, added in the line decorations the editor already
  rebuilds on each selection change, plus two CSS rules.

**Not chosen.** Hiding marks (live preview): a far bigger change with the risks above.
A setting to turn it off: no one has asked, and it would cost UI text.
