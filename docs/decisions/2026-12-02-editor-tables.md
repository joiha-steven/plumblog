# Editor: Tab between table cells, columns padded in the code font

Date: 2026-12-02. Section: docs/ARCHITECTURE.md, Admin and editor.

**Decision.** In a Markdown table, Tab and Shift+Tab move to the next or previous cell and pad
every column to its widest cell; Tab past the last cell adds a row. Table lines use the code
font, so the padding lines the columns up. The inserted table starts aligned, its first heading
selected. The text stays plain Markdown: padding is spaces in the source.

**Why.**
- The audit found Tab indenting the line inside a table, the caret landing before the
  placeholder ("SangCot 1" when typed), and columns never lining up. Typora and Obsidian move
  between cells on Tab and pad the columns.
- Padding only lines up in a monospace font; the proportional text font would still zigzag.
- Width is counted per grapheme (`Intl.Segmenter`), so a decomposed Vietnamese letter is one
  column, and CJK and picture emoji count two, as monospace fonts draw them.
  Without `Intl.Segmenter` (Safari before 17.4, Firefox before 125) code points stand in, marks
  skipped: alignment degrades, the editor still opens.
- A table in a quote or a list item keeps its prefix (`> `, the indent) on every line; when
  lines start differently (a lazy quote line) Tab does what it did before, never moving text out.
- The header sets the columns: cells past it are hidden by GFM, so they stay as typed at the
  row end instead of growing a visible column.
- Aligning on Tab, not on every key, keeps typing in a cell free of jumps.
- Tab stays one row of the key table: in a table it moves between cells, in a list it nests the
  item, so the sheet shows one key with both meanings.
- A cell selected by Tab shows no format bubble: it would cover the header row while the writer
  moves on. Selecting the same text by hand still shows it.

**Not chosen.** Rendering the table as a grid while editing: that is live preview (PR C).
Aligning tables on save: a table typed raw stays as typed until the writer presses Tab in it.
