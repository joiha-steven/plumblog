# Installing and activating plugin packages

Date: 2026-12-09. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456, step D
part 2.

**Decision.** Plugins install through the theme's zip route and code, with a kind, never a copy.
`POST /api/v1/packages/zip` takes either kind: the packages module reads the zip and answers its
`kind`; the wasm loads the document as that kind (a plugin: `PushedPlugin::parse`, the hash,
`plugin_package::check`, which is `Plugin::load` plus `package_problems`) and hands the same kind
back to `zip_post`, never one from the client. A plugin zip also needs `plugin.manage`. The
answer adds the `hosts` the plugin declares and the `slots` its partials fill, so the CLI and the
admin show them at install. `PUT /api/v1/packages/plugins/active` (`plugin.manage`) takes
`{id, version}` or `{id, off: true}`; rollback is activating the `previous` row, as for themes.

Migration 0038 recreates 0033's partial unique indexes keyed by
`(kind, CASE WHEN kind = 'theme' THEN '' ELSE id END)`: themes keep one active and one previous
row; each plugin id gets its own pair, so several plugins are active at once.

The activation batch moves the rows of that id, then recomputes `site.plugin_packages` from the
active rows (sorted by id) and bumps `content_version` only when the value changes, so a repeated
call is free and a value a restore left behind is mended. Every row statement carries one guard:
the target row exists and is not active, no other active plugin has its name (the part after the
slash, which is what the reader and the options key by), and fewer than 16 other plugins are
active. A guard that fails leaves the batch a no-op; the module then reads why and answers 409
`store.conflict`.

Activating does not enable a plugin: Settings > Plugins does, as for a bundled one. Options are
keyed by name, so they carry over between versions.

**Why.** One install path means one set of checks, one key pin and one place to fix. Guards in
SQL keep the batch correct under a concurrent activation without a read-then-write race.

**Not chosen.**

- A plugin document route (`POST .../plugins`, like `.../themes`): the CLI and the admin both
  install zips; the document route exists for themes only because it predates zips.
- Activation that also enables: enabling is a site setting with its own switch and markers;
  mixing them would make "roll back" change what is on.
- A new error code for a name clash: `store.conflict` already means "the site's state refuses
  this", and the CLI and admin say the two causes in one message.
