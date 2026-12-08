# Installed plugins ride the installed-theme slot

Date: 2026-12-08. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456, step D.

**Decision.** Migration 0037 adds `site.plugin_packages`: the active installed plugins as
`<author>/<name>@<version>#<hash16>` joined by `,`, sorted by id, NULL for none. Only the
activation batch writes it, together with `content_version + 1`. Pages already read the site row
for the content version and `theme_package`; they read this column in the same statement.

The Worker's one slot per isolate is keyed by the pair (`theme_package`, `plugin_packages`): a
request with the same pair costs one compare. A new pair reads the theme document (if any) and
each plugin document from R2 once (at most 16 plugins), then builds one theme: the installed
theme, else the pushed one, else the default, with the bundled plugins plus the installed ones.
NULL/NULL keeps today's path and bytes (no slot, no extra work).

A plugin that fails anything (missing or bad document, hash, api range, `requires`, a bundled
plugin's name, a second plugin with the same name, over 16) is skipped and logged once per pair
as `plugin.package_invalid`; the page renders without it. A plugin whose read failed (a transient
R2 error) marks the slot incomplete: its pages are never cached or pre-rendered under the full
set's key, and the next request reads again.

**Why.** The theme slot already gives a one-compare steady state and a single loaded theme per
isolate; plugins change the same built theme, so they share its key and its build.

**Not chosen.**

- Reading the `packages` table per request: one more D1 query on every cache miss, for a value
  that changes only on activation.
- A page cache tag for the plugin set (like `-p<hash16>` for a theme): activation bumps
  `content_version`, which is in every page key already, so a tag would only lengthen keys.
