# demo-bar

A thin bar at the top of a public demo site: Demo, Admin, Feature tour (`/the-feature-tour`), GitHub.

- **Slot:** `body_start`. No option, no script; the labels are the plugin's own text in `locales/` (en, vi).
- **Only on a demo site:** `requires = ["DEMO_MODE"]`, so without that Worker binding the plugin is inactive even when switched on (the same check the server makes: the value must be `1`, so `0` or no secret both mean no bar).
- **Use:** turn it on for a demo site only (Settings > Plugins). A disabled plugin costs zero bytes.
- **Links:** `/admin/`, `/the-feature-tour` and the project's GitHub page are fixed in the partial.
