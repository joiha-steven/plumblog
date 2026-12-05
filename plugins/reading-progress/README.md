# reading-progress

A thin bar at the top of each post that fills as the reader scrolls through the article.

- **Slot:** `body_end` (post pages only; nothing is sent on other pages).
- **Option:** `thickness`, thin (2 px, default) or thick (5 px).
- **How:** a fixed `aria-hidden` bar and a small inline script, no extra request. The bar is out of the flow, so the page never shifts. It uses the theme's accent color in light and dark. The first state comes from an `IntersectionObserver` (or the next frame without one), so loading a long post never forces a layout.
- **Size:** CSS 413 B (295 B gzip, before minifying), inline script 576 B (356 B gzip).
