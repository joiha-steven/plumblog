- 2026-12-14 The split view shows the post at its real size and keeps both sides at the same place. It replaces the "Desktop is the default" part of 2026-12-09-exact-preview; that decision's sandbox, channel checks, failure notes and parity test stay. The owner tried the split view on a real blog: a 1440 page shrunk into half a window drew text at about half size, and the preview did not follow the writing.

Status: Accepted

  **Fit is the default size.** The frame is laid out at the pane's own width, never scaled, so text is the reader's size and the theme lays out for that width. Phone, Tablet and Desktop stay, to check an exact device layout, scaled as before and labeled with the percentage when smaller. The choice is stored under a new name (`size` in `pb.preview.<user>`), so a device saved by an older admin is dropped once: everyone who had the old default gets Fit.

  **The divider** between the two sides drags, moves with the arrow keys (Shift for bigger steps, Home and End to the ends) and resets to half on double-click. The writing column keeps at least 400 px and the preview 360 px; the share is remembered per user.

  **Sync is by source line, not by percentage.** Images, code and headings have different heights on the two sides, so equal percentages drift apart within a screen. The admin preview, and only it, renders each block with `data-src-line` (the markdown renderer's `source_lines` option, off everywhere else); the reader page is unchanged, which a test checks. Both sides map a line, with a fraction for the place between two marked blocks, to a height in their own layout.

  **No loop.** The page reports its line only for a scroll the reader made, not one the editor asked for; the editor ignores its own scroll events for a moment after moving itself, and the preview's reports for a moment after the writer scrolls. Typing keeps the caret's block in view without otherwise moving the preview.

  **No toggle.** Sync has one rule (the side you scroll leads), so there is nothing to switch off. At the end of a post the shorter side stops at its bottom and the last blocks may not line up exactly.
