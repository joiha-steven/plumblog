# 2026-12-03 post settings: an overlay that never moves the text

The post settings panel took a grid column from 1200 px, which pushed the writing column left each
time it opened. The owner disliked that and asked for a popup.

- Not a centered modal: it hides the text, is cramped for eight fields, and stops a glance back at
  the post while writing its excerpt or tags.
- Instead the panel never takes layout space (`web/admin/src/editor/publish.ts` `place`):
  - Room in the right margin (the rightmost visible column's box, gutter included, to the pane's
    edge minus the page gutter, at least `--drawer-min` 300 px): the panel sits there, `--drawer-w`
    340 px or narrower to fit, as a non-modal complementary region, no scrim. Measured, not a
    breakpoint, because the column's width follows the theme's reading size; with the default
    theme that is from about 1385 px (1440 gets it, 1366 gets the drawer).
  - Its right edge and top line up with the header's keys (`--gutter`) and the toolbar
    (`--sp-12`), clear of a pane scrollbar. The selection bubble stops short of it beside the
    text, since the panel sits above it.
  - Otherwise a drawer over the text from the right (soft `--sh-pop` shadow, the light `--scrim`
    that closes it on click), a modal dialog with focus kept inside; on phones (< 600 px) a
    full-height sheet with the same content.
  - Both hang in the editor body under the header (it used to start at the top of the screen and
    covered the settings toggle at 768-1199 px, so the toggle could not close it): the toggle stays
    in view, and a click on it lands on the scrim, which closes the panel.
  - It is re-placed on resize (of the body, the panes and the columns, so a scrollbar appearing or
    a font loading counts) and on a view change (write, split, preview), so a narrowed window
    turns the side panel into the drawer.
- The page lock (`html.lock`, `overflow: hidden` on the panes) is gone: hiding a pane's scrollbar
  moved the text by the scrollbar's width on systems with classic scrollbars. The scrim is outside
  the panes, so wheel and touch on it cannot scroll the text, and the panel contains its own overscroll.
- Text typed into the tag field but not yet a tag is kept when the panel closes and put back on
  reopen; every other field is already saved as it is typed.
- Motion: the existing `slide` (drawer), `fade` (side panel) and `rise` (phone sheet) at `--dur-2`;
  none under `prefers-reduced-motion` (the global rule). The panel is fixed or absolute, so opening
  it shifts nothing (CLS 0).
