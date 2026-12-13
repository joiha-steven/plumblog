# Architecture

The design document, one file per area in `docs/architecture/`. Every decision lives in the file of the area it affects.
When a decision changes, edit that file and add one file to `docs/decisions/` (see Decision log).


This file is an index. Each area lives in its own file under `docs/architecture/` (read the one you are touching). `scripts/check` caps every file there in words and line length, so a file that grows is split, not stretched. Older references of the form "docs/ARCHITECTURE.md, <Section>" resolve through the table below.

| File | Covers |
|---|---|
| [`overview.md`](architecture/overview.md) | Product, Principles, Platform (what runs where, jobs, limits), Code layout (crates and the dependency graph). |
| [`site-state.md`](architecture/site-state.md) | What belongs to one site and where it is kept. |
| [`storage.md`](architecture/storage.md) | D1 and R2 layout, migrations, backups and restore. |
| [`auth.md`](architecture/auth.md) | Roles, sign-in, passkeys, recovery, invites, sessions, demo mode. |
| [`rate-limits.md`](architecture/rate-limits.md) | Rate limits, the daily upload cap, and the generated table of every write route and what limits it. |
| [`content.md`](architecture/content.md) | Posts, pages, Markdown rules, images. |
| [`reader.md`](architecture/reader.md) | Home and listings, security headers, redirects, URLs, slugs, reading from D1. |
| [`reader-comments-dates.md`](architecture/reader-comments-dates.md) | Comments and the comments module, installable web apps, dates. |
| [`mail.md`](architecture/mail.md) | Outgoing email: the owner's comment digest, its settings, job and limits. |
| [`themes.md`](architecture/themes.md) | Theme folders, options, templates, slots, core sheets, fonts. |
| [`theme-tooling.md`](architecture/theme-tooling.md) | Footnotes as sidenotes, theme commands, pushed themes, the template reference. |
| [`plugins.md`](architecture/plugins.md) | Plugin and option declarations, theme and plugin packages. |
| [`plugin-server.md`](architecture/plugin-server.md) | Plugin server parts: the plugin Worker, `[server]`, events, the permissioned API, results in page data. |
| [`admin-editor.md`](architecture/admin-editor.md) | The editor and every admin screen. |
| [`admin-build.md`](architecture/admin-build.md) | Build and serving, API client, preview, editor load, media library, design language. |
| [`ai-access.md`](architecture/ai-access.md) | The `blog` CLI, HTTP API, API tokens and scopes, the route table. |
| [`ai-api.md`](architecture/ai-api.md) | Saves, media, export, tags, redirects, option routes, MCP, outgoing webhooks, guides. |
| [`log-anonymity.md`](architecture/log-anonymity.md) | What is logged, retention, the log API; anonymity mode. |
| [`analytics.md`](architecture/analytics.md) | Built-in privacy-first stats: collection, rollups, the stats screen. |
| [`engines.md`](architecture/engines.md) | Cache keys and rules; the typography engine. |
| [`testing-budgets.md`](architecture/testing-budgets.md) | Test layers, size and speed budgets. |
| [`release.md`](architecture/release.md) | Release pipeline, signing, updates. |
| [`process.md`](architecture/process.md) | Which docs may exist, the roadmap phases, the decision-log convention. |

| Former section | File |
|---|---|
| Product | `architecture/overview.md` |
| Principles | `architecture/overview.md` |
| Platform | `architecture/overview.md` |
| Code layout | `architecture/overview.md` |
| Site-specific state | `architecture/site-state.md` |
| Storage | `architecture/storage.md` |
| Users and auth | `architecture/auth.md` |
| Content | `architecture/content.md` |
| Reader site | `architecture/reader.md`, `architecture/reader-comments-dates.md` |
| Mail | `architecture/mail.md` |
| Themes | `architecture/themes.md`, `architecture/theme-tooling.md` |
| Plugins and options | `architecture/plugins.md` |
| Theme and plugin packages | `architecture/plugins.md` |
| Admin and editor | `architecture/admin-editor.md`, `architecture/admin-build.md` |
| AI surface | `architecture/ai-access.md`, `architecture/ai-api.md` |
| System log | `architecture/log-anonymity.md` |
| Anonymity mode | `architecture/log-anonymity.md` |
| Analytics | `architecture/analytics.md` |
| Cache engine | `architecture/engines.md` |
| Typography engine | `architecture/engines.md` |
| Testing | `architecture/testing-budgets.md` |
| Budgets | `architecture/testing-budgets.md` |
| Release | `architecture/release.md` |
| Documentation | `architecture/process.md` |
| Roadmap | `architecture/process.md` |
| Decision log | `architecture/process.md` |
