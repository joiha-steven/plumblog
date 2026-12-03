# back-to-top

A button that appears after the reader has scrolled one screen and takes them back to the top.

- **Slot:** `body_end`.
- **Option:** `posts_only`, show it on post pages only (default off: every page).
- **How:** the label ("Back to top") is the plugin's own text in `locales/`, so it follows the page language. The button is fixed, 44 px, keyboard-focusable; smooth scrolling is skipped when the reader prefers reduced motion. A click hands focus to the main content (`#main_content`, no ring), so a keyboard reader carries on from the top without the skip link popping up. Its first state comes from an `IntersectionObserver`, so loading a long post never forces a layout. Without JavaScript it stays hidden.
- **Size:** CSS 1382 B (699 B gzip, before minifying), `assets/back-to-top.js` 1474 B (765 B gzip).
