# reading-progress

A thin bar at the top of each post that fills as the reader scrolls through the article.

- **Slot:** `body_end` (post pages only; nothing is sent on other pages).
- **Option:** `thickness`, thin (2 px, default) or thick (5 px).
- **How:** a fixed `aria-hidden` bar and a small inline script, no extra request. The bar is out of the flow, so the page never shifts. It uses the theme's accent color in light and dark.
- **Size:** CSS 413 B (295 B gzip, before minifying), inline script 365 B (270 B gzip).
