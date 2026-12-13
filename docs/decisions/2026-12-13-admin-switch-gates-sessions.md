# The admin's update switch holds back sessions, not owner API tokens

Status: Accepted

Decided on 2026-12-13 for the plugin Worker deploy route (issue #723, part A). It refines `2026-12-10-admin-updates-switch.md` for routes that are not session only.

- `admin_updates` stays the one switch for Cloudflare writes made from the admin. While it is off, `POST /api/v1/plugins/jobs/deploy` from a session answers 403 `update.admin_disabled` before any lease or Cloudflare call, as the `update.*` routes do.
- An owner API token is not held back. The `blog` CLI calls the route that way, passing its own Cloudflare token in the body, and it already holds that power on the account. Gating it would leave plugin code stale after `blog deploy` for an owner who keeps admin updates off.
- An API token must send its own Cloudflare token; only an admin session may use the remembered one (else a leaked owner token could deploy its own code with it): `update.token_missing`.
- Rejected: the CLI building `<name>-jobs` itself. It would copy about 500 lines of the Worker's assembler, could not reach `JOBS.uninstall` (a service binding with no HTTP address), and would not share the updater's lease. `deploy_jobs` stays the one assembler.
- Writer, read and media_clean tokens, and a demoted owner's token, are refused for want of the permission, whatever the switch.
