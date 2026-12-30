# Removing a plugin runs its own uninstall hook

Status: Accepted

Decided on 2026-12-15 (issue #926).

- Problem: removal needs a plugin switched off, and switching off redeploys `<name>-jobs` without its code. At removal the runtime answered `uninstall` with `not_bundled` and only dropped the tables: the plugin's own clean-up never ran.
- Choice: the one-call removal carries the part for one deploy. After the older versions go, `deploy_jobs` uploads the switched-on parts plus this off one (`carry`), `uninstall` reaches the plugin's hook, the data is forgotten, the last version is deleted, then `deploy_jobs` uploads again without it. Off parts are never uploaded otherwise; switching off still keeps the data (decision `2026-12-13-plugin-off-keeps-data`).
- Failure rules: neither deploy stops the removal. A failed or refused deploy (no token, admin updates off, Cloudflare down, `update.run_busy`) is one `plugin.changed` System log line, `action` `plugin.remove`, `step` `carry` or `drop`. Without the carried code the runtime still drops the tables. Code left after a failed `drop` gets no event and the next deploy drops it, as after a failed switch-off redeploy (decision `2026-12-14-plugin-off-always-works`).
- No answer to `uninstall` on this path: the blog forgets its data anyway and logs it; the next deploy's reconcile sends `uninstall` to the install state still in the plugin Worker. A removal that waited on a down plugin Worker would leave an owner unable to remove a plugin at all. The gone-plugin clean-up route keeps its 503.
- Rejected: keeping off parts bundled. An off plugin's code would stay loaded, and updating an off plugin would need a redeploy.
- Rejected: a separate Worker only for `uninstall`. A second Worker, D1 binding and deploy path for one event.
- Wait for the new upload: Cloudflare routes `JOBS` to it only after a few seconds. On the first drill the `uninstall` sent right after the carry deploy reached the old code (`not_bundled`), so the hook never ran. The removal now asks `info()` until the part is listed, up to 10 tries 1 s apart, and then sends `uninstall`; past that it logs `plugin.unavailable` (step `live`) and sends it anyway. The fake binding copies the delay (`carried` in jobs-fake.mjs).
- The token: an admin session uses the remembered one; an API token sends its own, so the `blog` CLI removes with `POST` on the same path and `token` in the body. The remembered token stays out of reach of an API token: a leaked one could install a package and have its code deployed by the carry.
- Two removals at once: each claims its own row in `log_claims` (`plugin.remove:<id>#<request>`, one conditional insert, before the versions are read), the second answers 409 `update.run_busy`, so `uninstall` goes once. The row's minute is when it ends (five minutes on), so the sweep `claim_log_minute` runs keeps it; the holder deletes only its own row.
