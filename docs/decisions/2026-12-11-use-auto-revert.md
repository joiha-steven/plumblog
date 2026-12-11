# A theme switched to by hand is tried before it is kept

Date: 2026-12-11. Section: docs/architecture/plugins.md, Theme and plugin packages.

Status: Accepted

**Decision.** `PUT /api/v1/packages/themes/active` with `{id, version}` (Use, and Roll back,
which is a Use of the `previous` row) gets the same guard an update has (decision
`2026-12-10-update-auto-revert`): once the version is active, the request renders home and the
newest post with it (`package_smoke`). When one fails, what the Use replaced comes back and the
owner is told.

- **What is restored.** `use_revert` runs in one batch, each statement held to the site row
  still naming the failed version (an owner's switch made meanwhile is never undone), the site
  row last: the failed row goes back to `installed`, the replaced theme becomes active again
  (or the bundled theme, `theme_package = NULL`, when none was active), and the row the Use
  pushed out of the rollback slot returns to it. A Roll back that fails ends where it began.
- **A change in between.** The "before" is read ahead of the switch, so each restoring statement
  first checks the state the switch would have left (the replaced theme in the rollback slot, or no
  rollback row when the bundled theme was in use), and the site row moves only when the rows did.
  When another switch landed first nothing is written; if the failing theme is still the one in
  use the answer is 500 `package.revert_failed` ("switch by hand"), else the owner's switch stands
  and a `theme.changed` warning (`use_revert_skipped`) is logged. The update path shares this code
  (`packages-revert.mjs`).
- **Answer.** 200 with the list and `reverted {id, version, back_id, back_version, reason}`
  (`back_*` empty for the bundled theme). The update path keeps its own `reverted {version, from,
  reason}`; a client tells them apart by `id`. If the switch back itself fails: 500
  `package.revert_failed`. If the site names another theme by then, the list is answered as is
  and a `theme.changed` warning (`use_revert_skipped`) is logged.
- **Log.** New warning kind `theme.use_reverted` (subject: the used reference; fields `id`,
  `version`, `back_id`, `back_version`, `path`, `detail`), kept in anonymity like
  `theme.update_reverted`. A smoke that cannot conclude keeps the Use and logs `theme.changed`
  with action `use_unchecked`.
- **Limits.** Only home and the newest post are tried. `{default: true}` is not tried: it goes to
  the theme deployed with the site (the bundled one, unless `blog theme push` put another there). Plugins are not covered.
- **Admin.** A persistent notice (`admin.packages.use_reverted`, or `..._default` when the
  bundled theme stays in use); the mock's `?use=reverted` shows it.
- No migration.
