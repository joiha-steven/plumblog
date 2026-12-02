# Editor: focus mode quiet, wrapped list and quote lines hang

Date: 2026-12-02. Section: docs/ARCHITECTURE.md, Admin and editor.

**Decision.**
- Focus mode dims body paragraphs only, never the title.
- Turning focus mode or typewriter scrolling on or off is announced in a screen-reader status, not a
  toast. Toasts stay for errors (a failed save, an upload refused).
- A wrapped line of a list item or quote starts under its text, not under the mark. This covers
  `- `, `10. `, nested items, `- [ ] ` and `> - `.

**Why.**
- The audit found the title dimmed in focus mode, and a toast on every toggle while the toolbar
  already shows the state.
- On a phone a long list item wrapped under its bullet, so the list read as one block.
- Hanging needs the prefix's width. The admin's CSP refuses inline styles, so each line gets a class
  per step of `--hang-step` (1/16 em, a token) instead (editor.css lists 96, up to 6 em). That is under a pixel off at 23 px.
- The width is measured once per prefix string with canvas, in the editor's font plus its
  letter-spacing (canvas leaves letter-spacing out: 1 px over six characters in Inter). The cache key
  holds both, so a theme or size change measures again. Only the visible lines are decorated.

**Found not to be bugs.**
- The audit's focus-mode "jump" (the pane scrolled 385 px) came from Playwright's `click()`. It
  scrolls a target into view before pressing, and for a button in the sticky toolbar that moves the
  pane. A real press does not move the text. The test now presses with the mouse and checks that the
  text stays within 2 px.
- The bottom bar did not cover the last lines with the caret at the end. The test keeps that held.
