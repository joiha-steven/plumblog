# demo-bar

A quiet one-line strip at the top of a public demo site: a "Demo" badge, one short sentence (shown whole when the strip is wide enough for it, otherwise not at all: never cut off with an ellipsis, never wraps), and plain links: Admin (with an arrow), Feature tour (`/the-feature-tour`), GitHub. It uses the theme's own tokens, so light and dark both work.

- **Slot:** `body_start`. No option, no script; the labels are the plugin's own text in `locales/` (en, vi).
- **Only on a demo site:** `requires = ["DEMO_MODE"]`, so without that Worker binding the plugin is inactive even when switched on (the same check the server makes: the value must be `1`, so `0` or no secret both mean no bar).
- **Use:** turn it on for a demo site only (Settings > Plugins). A disabled plugin costs zero bytes.
- **Links:** `/admin/`, `/the-feature-tour` and the project's GitHub page are fixed in the partial.
