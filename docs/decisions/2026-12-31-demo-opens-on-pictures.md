# The demo opens on pictures

Status: Accepted

Date: 2026-12-31. Issue #958.

Context: the demo's home was a plain text list. A visitor saw no picture and could not tell that the theme has
three styles without signing in to the admin.

- **The seed sets `list_layout` to `grid-large`.** The style stays Writer, the default, so the demo still shows what a new
  blog looks like, one option away. `site.json` holds it under `theme_options` and `scripts/demo-import` applies it like a
  setting: compared first, printed in the plan, skipped by `--no-settings`.
- **A pinned post shows the three styles as pictures**, screenshots of the seed itself (`tools/demo-style-shots.mjs`).
  Its cover, the three front pages side by side, is the first thing on the home page.
- **Every post on the first home page has a cover**, so no card falls back to a letter. `picture-grid`, until now only on
  the demo, joins the seed.
- **Rejected: a site per style.** Three more sites to deploy, back up and keep on one version, for a
  look that a picture shows.
- **Rejected: a style switch for readers.** It would exist for the demo only, and every cached page would need a copy per style.
- **Cost:** a heavier home page (pictures of the cards). The first row loads eagerly and the rest lazily, as the theme already
  did; the cover's 960 px size is kept near 28 KB (`sizes_quality` in `media.json`).
