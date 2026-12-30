# Scheduled updates of plugins with a background part use the stored token

Status: Accepted

Decided on 2026-12-15 (issue #892). Supersedes the "daily auto-update has no Cloudflare token" bullet of `2026-12-14-plugin-off-always-works.md`.

- The scheduled run (`Principal::Auto`) may redeploy `<name>-jobs` with the blog's one stored token (`CLOUDFLARE_TOKEN`, decision `2026-12-14-one-token`; the old `UPDATE_TOKEN` while it is still there), as an admin session may: `Remembered::for_principal`. An owner API token still must send its own.
- Why that is safe: the run installs only what the owner switched on for automatic updates, only a patch of the version in place, signed by the pinned author key, with no new outside host or permission (browser or `[server]`); anything else waits for a click as before. The redeploy goes through `deploy_jobs`, under the updater's lease, so it never overlaps an update or another deploy.
- Still held for a click, with the existing line ("waits for your click ... needs your Cloudflare token", `kind:id@version!token` in `package_update_held`): a plugin whose background part is on when no token is stored, before anything is downloaded.
- A stored token Cloudflare refuses (revoked, or missing a permission the deploy needs): the update is installed, put back when the redeploy fails, held the same way, and one System log line `auto_update_undone` carries the `update.token_*` code. The next run does not try that version again; the owner's click does.
- The admin's "Allow updates from the admin" switch does not hold it: that switch gates the admin's Cloudflare writes, and the owner chose this package's automatic updates separately.
- Rejected: checking the token's permissions before the download. It costs calls every day for a refusal the redeploy reports anyway, and the put-back already leaves the blog as it was.
