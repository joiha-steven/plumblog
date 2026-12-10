# Pushed theme files are served sandboxed

Status: Accepted

Date: 2026-12-10. Issue #674.

Package files under `/_pkg/` get `Content-Security-Policy: sandbox`. A pushed theme's files under
`/_theme/<name>/` are static assets served by Cloudflare with only the root `_headers` rules, so
an `.html` or `.svg` among them, opened directly, ran script on the site's origin.

Decision: `scripts/assemble-assets` adds a `/_theme/*` rule with the same `sandbox` value.
- The header affects only a document opened on its own. Styles, scripts and fonts a theme page
  loads are unchanged, and the theme's own scripts run as before.
- The built-in themes under `/theme/` are our code and keep no sandbox.
- Refusing active types in `blog theme check` was not chosen: a theme may legitimately ship a
  standalone `.svg` or `.html`, and the header makes them harmless without taking them away.
- A theme is still trusted code once installed. This is defence in depth, as the issue says.
