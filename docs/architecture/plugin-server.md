# Plugin server parts

The contract between the blog Worker and the plugin Worker, version 1 (decision `2026-12-13-plugin-worker`, issue #723).
The types are `plumblog_model::plugin_server`; its tests pin every JSON shape below, so this page and the code cannot drift apart silently.
What a browser part is (options, slots, JS/CSS) stays in `plugins.md`.

## Shape

- Every blog has two Workers: the blog Worker `<name>` and the plugin Worker `<name>-jobs`, with its own D1 `<name>-jobs`. Both carry the Cloudflare tag `plumblog:<name>`; the plugin Worker's description names its blog.
- The plugin Worker has no route and no `workers.dev` address, no cron, and one binding: `DB`, its own D1. It never sees the blog's D1 or R2.
- The blog Worker binds it as the service `JOBS`. Without that binding (a blog not yet upgraded) the blog works as before and no server part runs.
- One plugin, two optional parts: a browser part (today's plugin) and a server part (the `[server]` table). A plugin may have either or both; one Plugins screen, one Install.
- The plugin Worker carries the runtime (`plugin-worker/`) and the `server/` files of every server part that is switched on, uploaded as plain ES modules plus a generated index that imports each entry: no bundler, so the admin and the CLI assemble the same upload.
- One Install for the owner: installing, updating, switching on or off, or removing a plugin with a server part redeploys `<name>-jobs` in the same action, through the admin's one-click updater path (the owner's own Cloudflare token, `crates/worker/js/update-*.mjs`, `release.md`), with progress and a plain error if it fails.
  A failed deploy undoes the change, so the screen never shows a part as on that is not deployed.
- The row says "not working yet" only while that deploy runs, or when the updater is not set up; then it names the one command to run, `blog deploy`. Loading plugin code without a redeploy (measurement 3) is a later improvement, not a precondition.
- Reader pages never call the plugin Worker. Server parts write results ahead of time into the blog's D1; pages read them like any other row.

## Manifest: `[server]`

```toml
[server]
entry = "server/index.mjs"           # a module under server/, lowercase path, .mjs
api = { min = 1, max = 1 }           # the server contract (SERVER_API), not the template api
plan = "free"                        # or "paid": refused on a Free account
events = ["daily", "post.published"] # beside install and uninstall, which every part gets
permissions = ["posts.read"]         # and/or "comments.read"; nothing else exists in v1
hosts = ["bsky.social"]              # outside hosts the server code fetches, at most 16
```

- Unknown keys, events, permissions or plans are refused. `ServerManifest::problems` names the structural faults; hosts follow `plumblog_render::check_hosts`. A `[server]` table without `api` fails to load.
- `[server] hosts` are what the server part fetches; `[capabilities] hosts` stay what the browser part loads. The admin shows both before install.
- A plugin whose `[server] api` excludes this core's `SERVER_API` keeps its browser part; its server part is not bundled and its row says why.

## Events v1

One envelope per plugin per event, sent as JSON:
`{"v": 1, "id": "...", "plugin": "<name>", "at": <ms>, "site": {"url", "lang"}, "kind": "...", "data": {...}}`.

| `kind` | When | `data` |
|---|---|---|
| `install` | The part is switched on or updated; sent before any other event and again each cron run until it succeeds | `{version}` |
| `uninstall` | The part is switched off or removed; its results are deleted after it | none |
| `hourly` | Once per UTC hour, from the blog's cron | none |
| `daily` | Once per UTC day, from the blog's cron | none |
| `post.published` | A post becomes published (by hand or on schedule) | `{post}` |
| `post.updated` | A published post is saved again | `{post}` |
| `comment.created` | A comment is stored, approved or not | `{comment: {id, post_id, approved, created_at}}` |

- `post` is `{id, slug, url, title, published_at, updated_at, tags}`: what the post's page shows. No event carries a reader's, commenter's or visitor's name, address, email, browser or location.
- Unknown fields must be ignored: a later core may add fields without a new `v`.
- `id` is stable per event, so a resent event can be skipped. v1 has no queue: post and comment events are sent once, after the save has answered (`waitUntil`); a lost one is caught up by the plugin's own `hourly` or `daily` (`posts.list` with `updated_since`).
- `hourly` and `daily` ride the existing 10-minute cron in slots of their own, never the daily upkeep's or the automatic updates' (`crates/worker/src/jobs.rs` names them); the cron gate in `entry.mjs` counts them as work. At most `MAX_DISPATCHES_PER_RUN` (8) events per cron run, oldest first; the rest wait.
- Missed hours are not replayed.

## The plugin's module

The entry's default export is `async handle(event, ctx)`. `ctx` holds:

- `call(request)`: one API request to the blog, answered by one response (below).
- `fetch(url, init)`: HTTPS only, to a declared `[server] hosts` entry, counted. The runtime replaces the global `fetch` with one that refuses, so code that skips `ctx.fetch` fails loudly.
- `db`: the plugin Worker's D1. A plugin's tables are named with its prefix, `ctx.prefix` (`p_<name with - as _>_`, `table_prefix`); it creates them on `install`. Uninstall drops them.
- What a throw or a rejected promise means: the event failed (logged), nothing else changes.

Server parts share one isolate. Permissions, hosts and table prefixes guard against mistakes and tell the owner what a plugin does; they do not isolate plugins from each other. The boundary that is enforced is the one between the two Workers: blog data only through the API, checked in the blog Worker.

## API v1

Each event is sent with a handle (an RPC stub) bound to that one plugin; the plugin Worker cannot name another plugin's handle. Requests are `{"op": ...}`, answers `{"result": ...}`.

| `op` | Needs | Answer |
|---|---|---|
| `posts.list` `{cursor?, limit?, updated_since?}` | `posts.read` | `posts {posts, next?}`, published only, newest update first, at most 50 |
| `posts.get` `{id}` | `posts.read` | `post {...post, markdown}` |
| `comments.list` `{post_id, cursor?, limit?}` | `comments.read` | `comments {comments: [{id, post_id, author, html, created_at, parent_id?}], next?}`, approved only |
| `results.put` `{key, value}` | nothing | `done`; `value` is JSON up to 16 KiB, at most 10,000 rows a plugin |
| `results.delete` `{key}` | nothing | `done` |
| `log` `{level, code, detail?}` | nothing | `done`; one System log line `plugin.log`, at most 10 an event |

A refusal is `{"result": "error", "code": ...}`: `plugin.permission_denied`, `plugin.not_found`, `plugin.bad_request`, `plugin.too_large`, `plugin.over_budget`, `plugin.unavailable`. Drafts, scheduled posts, pending comments, users, settings, media and logs are not reachable in v1.

## Results and page data

- Results live in the blog's D1, one row per plugin and key. A key is `site` or `post:<id>`.
- Page data gets `plugins.<name>.site` on every page and `plugins.<name>.post` on that post's page, for each plugin whose server part is switched on. A theme writes `{% if plugins["social-responses"].post %}`; the plugin's own partials see the same as `plugin.results`. Absent plugin, absent key: the part is not drawn.
- A changed value invalidates pages as the edit it resembles does: `post:<id>` as an edit of that post, `site` as a settings change. An unchanged value writes nothing, so a plugin may put the same result every hour. Write `site` rarely: it re-renders every page.
- Results stay when the plugin Worker is down; they go with `uninstall` (and are hidden at once when the part is switched off).

## Budgets and the System log

- Per plugin per event: 20 outside fetches, 20 API calls, 10 log lines, 15 s wall time (`MAX_*` and `EVENT_TIMEOUT_MS` in `plumblog_model::plugin_server`). Past one: the call is refused with `plugin.over_budget`, or the blog stops waiting.
- These numbers may change with the plan profile (`plan.rs`) after the real-account measurements; a plugin must handle `plugin.over_budget`.
- The runtime answers each event with `{outcome, fetches, calls, code?}`: `ok`, `failed`, `over_budget`, or `not_bundled`.
- System log lines carry the plugin's name: `plugin.event_failed` (event, code), `plugin.over_budget` (event, which allowance), `plugin.unavailable` (no binding, no answer in time, the plugin Worker down), `plugin.log`, and `plugin.changed` for install and uninstall of a part. A successful event writes one Worker console line, not a System log line.

## Failure

A broken, slow or missing plugin Worker never stops a page, a save or a cron run: the event is logged and dropped, pages render the last results or nothing. The blog never disables a plugin on its own for a failed event in v1.

## Versioning

`SERVER_API` is 1. Adding optional fields or new event kinds (sent only to parts that list them) keeps it. Removing or changing a field bumps it; the blog then still speaks the previous number for one release, and the CHANGELOG says so under "For theme and plugin authors".

## Free and Paid

- A blog uses two of the account's Workers and two D1 databases (to confirm against the Free limits, below).
- `plan = "paid"` cannot be installed while the site's plan (`cloudflare_plan`) is `free`; the admin shows it locked with the reason.
- Open until measured on a real Free account: whether service-binding calls count toward the daily request limit, whether each call gets its own CPU and subrequest limits, and whether a Worker can load plugin code without a redeploy. The decision lists them.
