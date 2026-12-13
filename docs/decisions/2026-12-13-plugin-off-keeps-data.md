# Switching a server plugin off keeps its data

Status: Accepted

Owner decision of 2026-12-13 on issue #723: switching off keeps the data, and only removing the plugin deletes it. This supersedes the removal order in `2026-12-13-plugin-worker.md` (the "Removal order" bullet and the reconcile's `uninstall`), where switching off uninstalled too.

- Switching a part off: `deploy_jobs` uploads `<name>-jobs` without its code. No `uninstall` is sent. Its tables and its `_runtime_installed` row stay, and its results in the blog D1 are hidden.
- Switching it on again: its code comes back. `install` is sent only if it was never installed, or its version changed (as before). Its tables and results are as it left them.
- Removed means the plugin's package is gone: its last installed version deleted with `DELETE /api/v1/packages/plugins/{author}/{name}/{version}`. That route alone starts removal: it sends `uninstall` (B's helper) while `<name>-jobs` still carries the code; on an answer, worked or failed (logged), the blog forgets the part's results and event slots; then the package is deleted and `deploy_jobs` uploads without the part. The runtime drops the plugin's tables and forgets its install state.
- `POST /api/v1/plugins/<name>/uninstall` only sends `uninstall`, for the CLI and the reconcile, on a package already gone; it never deletes a package. `deploy_jobs` sends `uninstall` only to a part whose package is gone and that still holds install state, so a removed part never gets it twice.
- The blog's event cron prunes a part's dispatch rows only when its package is removed.
- A bundled plugin cannot be removed, so its data is never dropped by a switch.
- The reconcile after a restore or rollback sends `uninstall` only to parts whose package is gone, never to ones only switched off.
- The weekly backup's `dump()` covers every table, switched-off parts' included.

Why: the owner switches a plugin off to pause it, not to lose what it built up. Removal is the one deliberate act. The owner's words: switching off keeps the data; only a full removal deletes it.
