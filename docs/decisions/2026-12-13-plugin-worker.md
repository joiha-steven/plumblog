# Server plugins: a second Worker per blog

Status: Accepted

Superseded in part by `2026-12-13-plugin-off-keeps-data.md`: switching off keeps data; only removing the package uninstalls.
Superseded in part by `2026-12-14-plugin-off-always-works.md`: a switch-off or a stop stands when its redeploy fails.
TODO: once joiha-steven/plumblog#885 lands, the blog mints an `UPDATE_TOKEN` secret and the scheduled run may use it.

Owner decisions of 2026-12-13 on issue #723; contract v1 written the same day.

## Where a feature goes

Every future feature is sorted by this one table (owner, 2026-12-13: truly simple for the owner, a clear split, no choices made afresh each time). `docs/architecture/plugins.md` repeats it; everything else links here.

| A feature that... | Goes in |
|---|---|
| every working blog needs (posts, pages, media, tags, feeds, sitemap, redirects, users/auth, backup/restore, updates, the plugin runtime itself) | core |
| only changes how pages look | theme |
| only adds something in the reader's browser (script, CSS, slot, option) | plugin, browser part |
| needs a schedule, outside fetches, its own data, or reacts to events | plugin, server part (the `<name>-jobs` Worker) |

Fixed rules, the same for every feature:

- Every blog has exactly two Workers: `<name>` and `<name>-jobs`.
- One Plugins screen and one Install button; the owner never sees the word "Worker". The only label for a server part is "runs in the background".
- Names are always Worker `<name>` and `<name>-jobs`, D1 `<name>` and `<name>-jobs`, R2 `<name>-media`, tag `plumblog:<name>`.
- A feature that does not fit the table is a question for the owner, not a new category.

## Decision

Every blog gets two Workers, on new installs and on updates alike: the blog Worker and one plugin Worker.
A plugin is one thing to the owner: a browser part (options, slots, JS/CSS, as today), a server part that runs in the plugin Worker, or both. One Plugins screen, one Install.
Themes stay in the blog Worker: templates and CSS are data, and a page view never crosses to another Worker. Pages read plugin results that were written ahead of time; without the plugin that part is simply absent.
The blog's existing cron sends `hourly` and `daily`; the plugin Worker has no cron. Plugin data goes in D1 tables prefixed per plugin, not KV (the Free plan allows about 1,000 KV writes a day).
The owner never sees the word "Worker": `blog setup`, `blog update`, `blog deploy` and the Deploy button handle both.

The contract is `docs/architecture/plugin-server.md`; the types are `plumblog_model::plugin_server`.

## Core and plugin

Core: the plugin Worker's runtime, the events, the permissioned API, results in page data, the System log lines, and creating, deploying and upgrading the second Worker.
Plugin: every feature on top. The first is Bluesky and Mastodon responses (#622).

## Naming

Everything one blog owns on Cloudflare starts with the blog's name `<name>` (default `plumblog`): Worker `<name>`, D1 `<name>`, R2 `<name>-media` (today), and now Worker `<name>-jobs` and D1 `<name>-jobs`.
The plugin Worker has no binding to the blog's D1; it reaches blog data only through the API. Both Workers carry the tag `plumblog:<name>`, and the plugin Worker's description names its blog.
One function in `crates/cli` derives every resource name from `<name>`, with a test. `MAX_NAME` (50) keeps `<name>-jobs` at 55 characters at most, a valid Worker and D1 name (E confirms on a real account).

## Why this shape for v1

- Events go out over RPC with a handle bound to one plugin, so the plugin Worker needs no binding back to the blog: no circular service bindings, the plugin Worker deploys first, and the blog decides per call which plugin is asking.
- Results live in the blog's D1, not the plugin's, so a page read never leaves the blog Worker and a down plugin Worker costs nothing.
- Permissions are only two reads. Writing its own results and logging need none. Drafts, users, settings, media and mail are out of v1: each is a long-term promise, added when a plugin needs it.
- Post and comment events have no queue in v1: sent once after the save answers. A plugin catches up from `hourly`/`daily`. A queue (like the webhook deliveries) is a later, compatible addition.
- Server parts share one isolate, so per-plugin rules (hosts, prefixes) guard against mistakes and inform the owner; they are not a sandbox. The enforced line is between the two Workers.
- `SERVER_API` is a number of its own: a template change should not break server parts, nor the reverse.

## Work split

Each part is its own PR off main, landing with `land-pr`. A, B and C run in parallel: no file is owned by two of them. Shared types are only read from `plumblog_model::plugin_server`; a part that needs a change there says so to the PM instead of editing it.

Shared files, decided once:
- `locales/*.toml`: B adds only the System log texts of its `plugin.*` kinds and lands first; C adds the Plugins screen keys and merges main before its last push. Nobody else edits locales before D.
- `MAP.md`: this PR already lists `plugin-worker/` and `crates/worker/src/plugin_events/`; no part edits MAP.md.
- `README.md`: D only (one line once the first plugin works). Each part that changes what an owner sees adds its own `changes/` file (one file each, so they never conflict): A (two Workers on setup and update), C (the Plugins screen), F (backups cover plugin data).

### A: the plugin Worker, its build and deploy

Owns: `plugin-worker/` (new: `runtime.mjs`, its tests, the module-list script), `crates/cli/src/names.rs` (new), `crates/cli/src/setup.rs`, `setup/`, `deploy.rs`, `deploy/`, `deploy_button.rs`, the admin updater's Worker upload (`crates/worker/js/update-cloudflare.mjs`, `update-steps-deploy.mjs`, `update-jobs.mjs` (new)), `release/deploy-branch/`, `scripts/build-deploy-branch`, `docs/install.md`.

- Runtime: default export a `WorkerEntrypoint` with `dispatch(event, api)`, `info()` (with `stale`), `uninstall(event, api)` and `dump()`, per `plugin-server.md`: ctx `call`/`fetch`/`db`/`prefix`, counted allowances, global `fetch` refused, `DispatchReport`; install state in its own table `_runtime_installed` (outside every plugin prefix); after `uninstall` it drops the tables whose names start with `table_prefix(name)`, compared as strings, never `LIKE`.
- Removal order: on switch-off or remove, `deploy_jobs` first calls `uninstall(event, api)` on the running plugin Worker (its `ctx.call` answers only `log`), then uploads the Worker without that part. A failed `uninstall` is logged and does not block the removal. Either way the runtime then deletes the part's `_runtime_installed` row, so switching it on again sends `install`.
- The CLI twin (`blog deploy`) asks for `uninstall` through B's admin endpoint, never by dropping tables over the D1 API; if the blog Worker cannot be reached it refuses with a plain message and changes nothing.
- Bundle: the runtime plus the `[server]` entry of every server part switched on (bundled plugins and active packages), out-of-range `api` left out with a reason.
- `blog setup` creates D1 `<name>-jobs` and Worker `<name>-jobs` (no route, no workers.dev, binding `DB`), tags both Workers, and adds the `JOBS` service binding to the blog Worker. Deploy order: plugin Worker first.
- One Install: installing, updating, switching on or off, or removing a plugin with a server part redeploys `<name>-jobs` in the same admin action through the one-click updater's path (the owner's remembered or pasted token), with progress and a plain error; on failure the change is undone. A exposes this as one call the admin route uses (`deploy_jobs`, in `crates/worker/js/update-jobs.mjs`, new). The blog Worker's `deploy_jobs` is the one assembler of parts; `blog setup`/`blog deploy` create the resources and a runtime-only jobs Worker when missing, and `blog deploy` then asks the site to run `deploy_jobs` (step 3). Without the updater set up, the action still saves and the row names `blog deploy`.
- `blog update` and `blog deploy` on a one-Worker blog create what is missing, then deploy both. The Deploy button makes one Worker (Cloudflare deploys one Worker per button). On such a blog, the first Install of a plugin with a server part, or the first one-click update, creates `<name>-jobs` and its D1 through the updater path and token, jobs first, then redeploys the blog Worker with `JOBS`, in one click. If the saved token cannot, the Plugins screen says so plainly and asks for the same token the update asks for; owners are never sent to `blog deploy`. Until then a server part shows "runs in the background after you press Install", not an error. The admin's one-click update keeps the second Worker in step, and on a one-Worker blog either creates it (when the pasted token allows) or keeps the blog working without `JOBS` and says to run `blog deploy`.
- Accept: a names test (every resource from `<name>`, 50 characters still valid); a runtime test that uninstalling `a` leaves every table of `a-b`; a runtime test that after `uninstall` (worked, and failed) `info()` shows the part not installed and switching it on again recreates its tables; a CLI test that removal with the blog Worker down refuses and changes nothing; `deploy_jobs` tests with a fake Cloudflare API (progress, a refused token, a failed upload undoes the change, no token gives the `blog deploy` line); runtime tests in Node for dispatch, `not_bundled`, each allowance, refused global fetch and undeclared host; a deploy on a fresh local wrangler pair; `blog deploy` on a one-Worker blog leaves two.
- Must not touch: `crates/worker/src/`, `crates/worker/js/entry.mjs`, `crates/render/`, `web/admin/`, `migrations/`.

### B: the blog Worker side

Owns: `crates/worker/src/plugin_events/` (new: dispatch, the RPC handle and its checks, results store), one call each in `jobs.rs`, the post save path and the comment approval path (on arrival and on moderation), the one line that routes the uninstall endpoint in the API router, the cron gate in `crates/worker/js/entry.mjs`, a new file in `migrations/` (results, and each part's install backoff: failures and next try), `plugins` in the page data (`crates/render/src/data.rs`, the partial context in `crates/render/src/theme/env.rs`, and the Worker's page assembly), new `plugin.*` kinds in `crates/syslog/`, `docs/privacy.md` and `docs/threat-model.md` rows for the new boundary.

- Send events from cron slots of their own (at most `MAX_DISPATCHES_PER_RUN`, of which `MAX_INSTALL_RETRIES_PER_RUN` retry installs, with `INSTALL_BACKOFF_MS`) and after saves (`waitUntil`, every part at once, not counted in the cron cap, a cut part logged). `install` goes to each part `info()` shows without its current version installed.
- The signed-in admin endpoint `POST /api/v1/plugins/<name>/uninstall` (in `plugin_events/`, owner only), calling `JOBS.uninstall`; A's CLI and F's reconcile use it.
- `comment.approved` only to parts holding `comments.read`; `v` from `ServerManifest::speaks`.
- Anonymity mode: `plugin.log` keeps level and code and drops `detail` (`crates/syslog/src/event.rs` records why).
- Answer API calls with permission, size and allowance checks; results invalidate pages as the contract says.
- Page data `plugins.<name>.site|post`; plugin partials get `plugin.results`.
- Accept: Worker tests (`tools/worker-test/`) with a fake plugin Worker bound as `JOBS`: each event's payload, each refusal code (an unknown `op` is `plugin.unsupported`), install backoff and the retry cap, a pending comment sends nothing, results on a page, a page with the binding absent or the plugin Worker failing still 200, a cron run with no server parts loads no wasm (crongate test), System log lines; `scripts/perf` unchanged for a page without plugins; `migration-drill` for the new migration.
- Must not touch: `plugin-worker/`, `crates/cli/`, `web/admin/`, `crates/worker/js/update-*`, `crates/render/src/plugin*`.

### C: manifest checks and the admin

Owns: `crates/render/src/plugin.rs` and `plugin/` (read `[server]` apart from the rest into `ServerManifest`, so a table that fails to read, or a fatal problem, stops only the server part; today `deny_unknown_fields` refuses the whole file), `crates/render/src/problem.rs` codes for it, `crates/cli/src/theme/plugin.rs` and `check.rs` (`blog plugin check`), the package install checks (`crates/worker/src/plugin_package*`, `package_problems`: a server part installs as a package; `plan = "paid"` refused on Free), `crates/worker/src/api/v1/settings/plugins.rs` (each plugin's `server` facts, and the switch's call to `deploy_jobs`), the same call in the plugin install, use, update and remove routes (`crates/worker/src/api/v1/{packages,package_use,package_update}.rs`), `web/admin/src/options/plugins.ts`, `web/admin/src/packages/`, `locales/*.toml` keys for all of this, `guides/plugin.md`.

- The Plugins screen shows, before install and on the row: "runs in the background", what it does on a schedule (its events), the outside hosts (server and browser), its permissions, and a locked install with the reason for a Paid-only part on Free. Install, Update, the switch and Remove call A's `deploy_jobs` in the same action and show its progress and errors (C owns the screen and the route's call, A the deploy). The row says "not working yet" only while that deploy runs or when the updater is not set up (then: run `blog deploy`); B's `info()` read tells which parts the deployed Worker carries (until B lands, the field is absent and nothing is shown).
- Accept: `blog plugin check` findings for each `ServerProblem` and bad host, with tests; a manifest with `[server]` loads in the Worker; a `[server]` naming an unknown event or key still loads, with its browser part, and logs the problem once; admin tests for the label, permissions, hosts and the Paid lock; `ui-review` shots (375/768/1440, light/dark, en/vi).
- Must not touch: `plugin-worker/`, `crates/worker/src/plugin_events/`, `jobs.rs`, `entry.mjs`, `crates/cli/src/deploy*`, `setup*`.

### D: the first plugin (#622), after A, B and C

Owns: `plugins/social-responses/` only, its locales, its line in `guides/plugin.md` and `docs/privacy.md` (hosts it fetches). Browser part (a partial for after-post) and server part (`hourly`, `post.published`; `posts.read`; hosts for Bluesky and Mastodon). Off by default.
Accept: runtime tests with recorded answers (no live network), a demo deploy showing responses under a post, offline and empty cases.

### F: backup, restore, rollback, removal and anonymity for the second Worker, after A

Owns: `crates/cli/src/{backup,backup_cli,backup_cmd,dump,restore,restore_drop,anonymity}.rs` and `backup/`, `dump/`, `restore/`, `crates/cli/src/deploy/rollback.rs` (A's until A merges), the weekly backup's `crates/worker/js/backup-*.mjs`, `.claude/skills/throwaway-site/`, `scripts/drill-teardown`.

- `blog backup` and `blog restore` copy and put back the `<name>-jobs` D1 beside the blog's (same file layout, a `jobs/` part); the weekly backup adds the plugin Worker's `dump()` to its run.
- Reconcile, per `plugin-server.md`: after `blog restore`, `blog rollback` and a restore from the weekly copy, redeploy `<name>-jobs` with exactly the blog D1's switched-on parts (A's `deploy_jobs` path), `uninstall` (B's endpoint) each part installed but not switched on, and let B send `install` to each switched on but not installed. `blog rollback` rolls back both Workers, then reconciles.
- Anonymity mode switches the plugin Worker's Cloudflare logs off with the blog's.
- Deleting a blog in `throwaway-site` and `drill-teardown` deletes `<name>-jobs` and its D1, and checks both are gone.
- Accept: backup then restore onto an empty jobs D1 brings back plugin tables and `install` is not needed; restoring an old backup where X was on while it is now off, and one where X was off while it is now on, both end with the bundle, install state and tables matching the restored list (no `not_bundled`, no leftover `p1_x_` tables); a rollback test with both Workers; teardown test lists no `-jobs` leftovers.
- Must not touch: `plugin-worker/`, `crates/worker/src/`, `web/admin/`, `migrations/`.

### E: real Cloudflare drills, after A, B and F

Owns: nothing in code but `plan.rs` numbers and the measured facts in `plugin-server.md` and this file's follow-up decision. Uses `throwaway-site` on the Free and the Paid test accounts.
Accept: a fresh `blog setup` makes both Workers and both D1s; a one-Worker blog upgrades; events, API and results work end to end; the measurements below, each with its number and date.

Open measurements for E:
1. Do service-binding (RPC) calls from the blog Worker to the plugin Worker count toward the Free plan's daily request limit (100,000)?
2. Does each RPC call get its own CPU limit and subrequest count, and does a CPU overrun there fail only that call, not the blog's cron run?
3. Can a Worker load plugin code without a redeploy on Free? A later improvement, not a precondition: v1 redeploys `<name>-jobs` on every change. Also time that redeploy on Free (how long the owner waits).
4. Free limits on D1 databases and Workers per account: confirm "a blog uses 2 of each" against today's numbers.
5. Do RPC calls count against the calling Worker's subrequest limit (the cron run's budget)?
