# Editor shortcuts: one table, find in its own chunk

Date: 2026-12-01. Section: docs/ARCHITECTURE.md, Admin and editor.

**Decision.** Every editor shortcut lives in one table (`web/admin/src/editor/keys.ts`). The
keymap, the shortcut sheet (`Mod+/`), the tooltips and the menus' key hints all read it, so a key
that is shown is a key that works. Headings are `Alt+Mod+1..4` (`Alt+Mod+0` paragraph) and lists
`Shift+Mod+8/7/9`, as in Google Docs and Bear. Typing `*`, `_` or `` ` `` over a selection wraps
it instead of replacing it. Find and replace uses `@codemirror/search` with the admin's own panel,
loaded as its own chunk on the first `Mod+F`.

**Why.**
- Writers build habits from keys they can see: the tooltips and the sheet show the same table
  the keymap runs.
- `Mod+1..4` would take the browser's tab switching, and `Mod+T/W/N/L/R/Q` are the browser's.
  `Alt+Mod+digit` is free in Chrome, Safari and Firefox. On Windows, CodeMirror does not fall
  back to the key code when Ctrl and Alt are both held (AltGr), so keyboards that type a
  character with AltGr+digit still type it.
- Firefox keeps `Shift+Mod+P` for a private window and pages cannot take it, so preview there is
  `Alt+Mod+P`, and the sheet shows that one.
- A `*` typed over selected words deleted them: that loses text, and Typora, Bear and Obsidian
  all wrap instead.
- CodeMirror draws only the lines on screen, so the browser's `Ctrl+F` misses most of a long
  post. The search package is about 6.6 KB gzip with the panel, loaded only when used.
- IME: CodeMirror already ignores keys while a composition is open, and the keymap and the
  typed-mark wrap also check for it themselves. A worker test composes Vietnamese with
  `Input.imeSetComposition` and presses shortcuts mid-word.

**Not done.** Windows and Android IMEs were not run by hand. The composition test uses Chrome's
DevTools protocol, which is the same event path but not a real Telex or VNI program.
