# Plugin packages share the theme package format

Date: 2026-12-08. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456, step D (format layer).

**Decision.** A plugin installs from the same signed zip as a theme. Only the document differs.

- The document is the theme's shape plus `"kind": "plugin"`. `files` carries what `Plugin::load`
  reads: `plugin.toml.json`, `partials/<slot>.html`, `locales/<lang>.toml.json`, and the `css` and
  `js` files the manifest names (css is inlined, js is checked for existence). Every `assets/` file
  is also listed in `assets` with its SHA-256 and served as a file.
- A plugin's hash input starts `plumblog-plugin 1\n` (themes: `plumblog-theme 1\n`), so one hash
  never names the same content as both kinds. `PushedTheme` refuses a document whose `kind` is
  present and not `theme`; `PushedPlugin` refuses anything but `plugin`.
- Zip readers (Rust and JS): `kind` absent or `theme` is a theme, `plugin` a plugin, anything else
  (a wrong type too) is `document`. Old theme zips stay valid.
- References carry a kind: R2 key `packages/<kind>/<author>/<name>/<version>-<hash16>.json`, files
  under `/_pkg/<kind>/...`, served by the same JS route (listed files only).
