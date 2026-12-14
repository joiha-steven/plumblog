# Switching a plugin off always works

Status: Accepted

Decided on 2026-12-14 for the plugin Worker (issue #723, PR #888). Supersedes the "on failure the change is undone" rule of `2026-12-13-plugin-worker.md` for every change that stops a background part, and the stop part of `2026-12-09-plugin-stop-keeps-previous.md`.

- A switch-off (`PUT /api/v1/plugins/<name>` `{enabled: false}`) or a stop (`PUT /api/v1/packages/plugins/active` `{off: true}`, or a Use of a version without a running part) stands when the redeploy of `<name>-jobs` fails: Cloudflare down, no token, admin updates off. A misbehaving plugin must be stoppable during an outage.
- Why that is safe: the plugin Worker has no route and no cron; the blog is its only caller, and it sends events only to parts switched on in its own D1 (`plugin_events::parts::switched_on`). Off in D1 means no event, so the part's code no longer runs, though it stays uploaded until the next deploy. Results are hidden at once.
- The switch-off answers 200 `{"redeploy": {"error": "<code>"}}`; the row says it no longer runs, that its code stays until a redeploy works, and offers Retry (`POST /api/v1/plugins/jobs/deploy`, or the token prompt). One System log line, `undo` = `never`.
- A switch-on and a Use of a running version are still undone when their redeploy fails, so the screen never shows a part as on that is not deployed. A switch-on is refused (`update.run_busy`, nothing written) while another deploy holds the updater's lease: written meanwhile, that deploy could read the flag, carry the part, and this request's refused deploy would then undo the flag.
- A plugin gone from the build but stored on keeps its Off switch (switching it on is refused). The blog runs nothing of it, but it would run again the moment it came back. Rejected: switching it off by itself, which needs a write on some read path and loses the owner's choice for a plugin that is only briefly gone.
- The daily auto-update has no Cloudflare token (only an admin session may use the remembered one). A plugin whose background part is on is held for a click before anything is downloaded (`kind:id@version!token` in `package_update_held`, "press Update" on the row); its auto switch says so. Once the plugin is off the mark neither holds it nor shows.
  An update that adds a part is installed, put back when its redeploy fails, held the same way, counted as a full install, and the run stops.
