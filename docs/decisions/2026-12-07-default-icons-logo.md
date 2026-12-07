# The default site icon is the plumblog logo

The owner wants a blog without its own icon to show the plumblog logo, in the reader and the
admin, instead of the site's first letter on an accent disc. This replaces the reader part of
2026-12-03-plum-leaf-mark ("the reader site keeps its own icon, or the first letter") and that
decision's dark plate.

- One drawing: the clean trace of the owner's artwork (two paths, `crates/worker/src/mark.rs`),
  also used by the admin's sidebar. A `site_icon` still wins everywhere.
- The reader's plate is `#fbf9f8`, the default theme's light background, whatever the theme: the
  logo is plumblog's, not the theme's. The admin's plate stays pink, which tells the two apart.
- Plates are light in a dark color scheme too: plum on near-black disappears in a 16 px tab.
- The slit and page curl stay at 16 px (each is about 1 px or more), so there is no second,
  simplified favicon.
- The default PNGs (180, 192, 512 and the admin's 180, 12 KB in all) ship as static assets. The
  mark no longer depends on a letter or a font, so a new or CLI-only site has its home screen icons
  without opening Settings. `scripts/icon-render.mjs` draws them in plain Node, with no image
  library, and `scripts/check` fails if they differ from `mark.rs`. Embedding them in the wasm was
  rejected: it is close to its gzip budget, and 12 KB of PNG does not compress. The reader's files
  sit under `/_icon/` and the Worker serves them at the linked URLs (one asset read per edge miss),
  because a file at `/apple-touch-icon.png` itself would beat an owner's icon.
- The admin now draws PNGs only for a `site_icon`. Their inputs hash no longer includes the
  default marks, so PNGs stored for an owner icon go stale once after the update, until the owner
  opens Settings (the tab and manifest icon are unaffected). No migration: keeping the old hash
  would have meant keeping the letter drawing only to hash it, and spring's new background color
  changes that hash anyway.
- Updated sites keep the letter PNGs in R2 (`site/icon-*.png`) and their `site_icon_png_*` rows:
  unread without a `site_icon`, overwritten when one is drawn, so they are left alone.
- `/favicon.ico` stays a redirect, now to an off-site `site_icon` too (replaces that line of
  2026-11-29-site-icon-manifest-and-default-social): services that fetch only this file would
  otherwise show the plumblog logo for a blog that has its own. The target is the owner's setting,
  never anything from the request, so it is no open redirect.
