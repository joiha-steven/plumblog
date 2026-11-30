# back-to-top

A button that appears after the reader has scrolled one screen and takes them back to the top.

- **Slot:** `body_end`.
- **Option:** `posts_only`, show it on post pages only (default off: every page).
- **How:** the label ("Back to top") is the plugin's own text in `locales/`, so it follows the page language. The button is fixed, 44 px, keyboard-focusable; smooth scrolling is skipped when the reader prefers reduced motion. Without JavaScript it stays hidden.
- **Size:** CSS 1.2 KB (0.6 KB gzip, before minifying), `assets/back-to-top.js` 797 B (471 B gzip).
