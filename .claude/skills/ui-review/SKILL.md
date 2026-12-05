---
name: ui-review
description: Review any reader or admin UI change before it reaches the owner - mocks, PR screenshots and the final pass over a finished redesign. Use for every UI PR, every mock sent for the owner's OK, and after a theme or admin redesign lands.
---

# UI review

The owner should never be the one who finds an ugly or patched-together screen. Every rule
here comes from a miss that reached him: the wrapped plugin picker touching its box (#276),
a settings mock with browser-default controls, a see-through menu shot (#285), a lopsided
submenu inset (#285), a divider that stopped after 40 px (#287).

## Build on the real system, never a sketch

- Mocks and screens use the real components and tokens: the admin's `.select`, `.cb`, switch
  rows, confirm dialog and spacing tokens; the theme's tokens from `themes/spring/style.css`.
  No browser-default select, fieldset, checkbox or button, ever, not even "in the mock only".
- A new settings block is shot side by side with an existing screen at the same width
  (e.g. Settings > Appearance) and must be indistinguishable in rhythm: heading, field gap,
  hint gap, divider. List every value that differs.
- Shared structure lives in the shared stylesheet; a style file sets tokens only.

## Shots

- Widths 320, 375, 768, 1440; light and dark; en and vi; touch emulated below 768.
- States: rest, hover, pressed, focus (keyboard), open, empty, long text, error, loading.
- Shoot after motion settles (wait for `transitionend` or use reduced motion). Also shoot
  one frame mid-transition (~90 ms) for anything that animates in: nothing may be
  see-through over text.
- The admin scrolls inside its own box, so a full-page shot catches only the top: scroll the
  section under review into the viewport and shoot that.
- A refused or failed save: the control shows the saved value again, and no status line says
  "unsaved" next to a disabled Save.
- Run the layout audit at each width with the panel or menu open. Clean means no edge-touch,
  uneven gap, misaligned column, cut text or small tap target, not "no new findings".

## Zoom, every time

Open the 320 and 375 shots and crop each control. Check:

- Insets: a box inside a panel has the same left and right inset as its siblings; nested
  rows indent their text, not their box.
- Edges: no key, chip or label touches a container edge or a curved corner; wrapped rows
  have a real gap (>= 8 px), not the 2 px track padding.
- Rules and dividers run their full length (column height, list height), never stop short.
- Selected vs unselected is distinguishable in dark mode too.
- Radii match the token for that element class (images = item radius everywhere).
- Focus ring inside the control, round on round keys, never clipped by a panel edge.
- Long titles clamp where the design says; cards in a row stay aligned.
- Equal columns (a bottom bar): the longest label in en and vi fits its own column at 340-600 px
  with >= 6 px to a highlight edge; size the highlight by the label, not the column.
- Icons centred in their buttons: measure icon centre against button centre, then the gaps
  between glyphs.
- Skeletons, dividers and tints are visible: measure their colour against the background.
- An image beside text in a list: the text wraps under the image, not a narrow column all
  the way down.

If any crop fails, send it back with the crop and the measured numbers. Do not forward to
the owner and do not approve.

## Before the full check

A markup or class change: grep the whole repo (crates, tools/worker-test, tools/admin-test,
guides) for the old markup and class names, and run only the affected test files first.
Commit (the hook runs the quick check) and let CI run the full suite, not to discover pinned strings one by one.

## After a redesign lands

Do one pass over every reader page (home, post with TOC, tag, series, archive, search,
404, each language) and every admin screen at all widths and both themes, with the zoom
list above. File each finding as one issue with its crop; fix before telling the owner the
redesign is done.
