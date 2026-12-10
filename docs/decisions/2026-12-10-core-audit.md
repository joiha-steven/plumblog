# Core audit: what is not essential to a working blog (issue #616)

Status: Accepted (the audit is the record; no code moves until the owner decides each issue below)

A working blog needs: write and publish posts and pages, tags, media, the reader site (home, post, tag, search, feeds, sitemap), one owner sign-in, backup and restore. The AI surface (CLI, HTTP API, MCP) is the product's point and counts as core.

**The constraint that decides most verdicts:** plugins are declarative only (settings, HTML slots, browser JS/CSS, locales; `docs/architecture/plugins.md`). A plugin has no server code. So a feature with a Worker route, a D1 table or a cron step cannot move to a plugin today. Only the part that runs in the reader's browser can. The honest choices are: keep in core, move the browser half to a plugin, gate at build time, or build a server-plugin runtime (large, not recommended).

Sizes are lines of Rust/TS counted on 2026-12-10 (tests included). The whole Worker is about 4.25 MB raw, 1.66 MB gzip (budgets); the split by feature is in "Wasm bytes per feature" below.

| Feature | Where now | Size (lines) | Verdict | Cost to move | Risk |
|---|---|---|---|---|---|
| Stats (collection, rollups, screen) | `worker/src/stats`, `admin/src/stats`, migration 0013, `plugins/stats` beacon | 3,266 + 612 | **Keep, already split**: the browser beacon is a plugin; the server half needs D1 and cron, so it stays. Off costs nothing but its wasm. | n/a | n/a |
| Comments | `crates/comments`, `worker/src/comments`, `admin/src/comments`, tables in migrations 0001 (`comments`, `comments_enabled`), 0004, 0039, 0041 | 1,082 + 2,353 + 756 | **Keep, off by default; gate at build time** (issue 2). Not needed for a blog; needs routes and tables, so no plugin. | Large: a cargo feature across worker, admin and CLI | Medium: tests and the upgrade path must cover both builds |
| Outgoing webhooks | `crates/webhook`, `worker/src/webhooks`, `api/v1/webhooks.rs`, `admin/src/webhooks`, migrations 0001 (`webhooks` table), 0003, 0035 | 2,642 + 818 + 317 + 628 | **Keep** (issue 2 closed): 0.9% of the wasm. Useful to AI/automation owners, not to a blog. | n/a | n/a |
| Embedded default theme (Spring) | text files `include_str!`d into the wasm by `worker/build.rs` | about 41 KB raw per style, +2.2 KB gzip per new style (budgets) | **Keep in the wasm** (issue 3 closed): about 53 KB gzip, 3.2% of the wasm. Out of it, every cold isolate fetches the bundle before its first page and a failed fetch takes the site down. Revisit when the bundled styles pass 5 or the theme passes about 100 KB gzip. | n/a | n/a |
| Reader text of `en` and `vi` in the wasm | `locales/*.toml`, `crates/locales_embed.rs` | 23,870 lines in all seven files, 1.7 MB source | **Keep** (issue 4 closed): the other five languages already load from `/_i18n/reader.json`; `vi` is about 7 KB gzip (0.4%), and moving it adds a fetch on every cold `vi` page. | n/a | n/a |
| Package update check and one-click core update | `worker/src/package_updates`, `api/v1/update.rs`, `admin/src/update` | 1,489 + 238 | **Keep**: a self-hosted blog needs to update. | n/a | n/a |
| Typography engine | `crates/typography`, `render` | 2,566 | **Keep**: optional by design (decision 2026-12-07 core engines); not a plugin because themes call it at render time. | n/a | n/a |
| MCP server | `worker/src/api/mcp` | 928 | **Keep**: the AI surface is the product. | n/a | n/a |
| Feeds, sitemap, `llms.txt`, SEO | `render/src/feeds.rs`, `seo.rs` | about 900 | **Keep**: a reader and search engines expect them. | n/a | n/a |
| Redirects (rules, folders, prefixes) | `api/v1/redirects.rs`, `folder_redirects.rs`, `admin/src/redirects` | 209 + 156 + 242 | **Keep**: moving a site (WordPress imports) breaks without them. | n/a | n/a |
| Multilang, sections | model, store, reader | owner-decided | **Keep**: decisions 2026-12-10 and multilang. | n/a | n/a |
| Passkeys, invites, several users | `auth`, `api/passkey.rs`, `admin/src/users.ts` | 5,348 (auth crate) | **Keep**: a blog with more than one author needs them; one-owner mode already works with the first. | n/a | n/a |
| System log and anonymity mode | `crates/syslog`, `log-anonymity.md` | 1,726 | **Keep**: the AI debugs through the log; anonymity is an owner decision. | n/a | n/a |

## Wasm bytes per feature (#719)

`scripts/wasm-bytes` builds the Worker with symbol names and groups `twiggy top` by crate and module, measured 2026-12-10 on `main`. The build has no `wasm-opt` and keeps names, so every number is larger than the shipped wasm (compare the shares, not the bytes). Two limits of reading names: generic code (`core`, `alloc`, serde) is counted under "Runtime and libraries", and a route handler's async state machine is counted under the router, not under the feature it serves, so comments, webhooks and stats routes are in the router row, not in their own.

| Feature | KB | Share |
|---|---:|---:|
| Runtime and libraries (core, alloc, serde, url, js bindings) |   1075 |  22.4% |
| Router and API handlers (all routes, admin and public) |    820 |  17.1% |
| Theme engine (templates, render) |    667 |  13.9% |
| Reader pages |    282 |   5.9% |
| Storage (D1 queries, store traits) |    201 |   4.2% |
| Markdown |    171 |   3.6% |
| Math (LaTeX to MathML) |    127 |   2.7% |
| System log, i18n, model types |    116 |   2.4% |
| Stats |     88 |   1.8% |
| Cron jobs, package updates, plugin packages |     83 |   1.7% |
| Auth and tokens |     63 |   1.3% |
| Comments |     49 |   1.0% |
| Outgoing webhooks |     46 |   0.9% |
| Media |     19 |   0.4% |
| Code no name rule matched (closures, other crates) |     94 |   2.0% |
| Data (strings, embedded theme and locales, tables) |    745 |  15.5% |
| Imports and exports |    158 |   3.3% |
| **Total counted** |   4806 | 100% |

Left out (stripped in a release): 1913 KB of names, debug and binding metadata.

What it says for the moves above:

- The embedded default theme is about 225 KB (its files, plus the manifest and locale files in JSON form) and the sample posts another 61 KB, of the 745 KB of data: issue #721 can take roughly 5% of the wasm, and every new style adds to it.
- **The audit was wrong about locales.** Only `en` and `vi` are embedded; the other five languages' reader text is already loaded from `/_i18n/reader.json` (`crates/locales_embed.rs`). Issue #722 can save at most the `vi` reader text, not 1.7 MB.
- Comments (49 KB) and outgoing webhooks (46 KB) are about 2% of the wasm together, plus their share of the router. A build-time gate (#720) buys that much and no more.
- The theme engine (minijinja and render, 14%) and the router (17%) are the big parts, and both are the product.

## Opened issues (one per move worth doing)

1. #719: Measure wasm bytes per feature, so every later move has a real number. Done: `scripts/wasm-bytes` and the table above.
2. #720: Build-time gate for comments and outgoing webhooks. Closed, not done: comments 1.0% plus webhooks 0.9% of the wasm, and a gate means a second build, so no prebuilt release wasm for sites that turn them off.
3. #721: Serve the bundled default theme from outside the wasm. Closed, not done: 3.2% of the wasm against a fetch before every cold first page and a site-down failure mode.
4. #722: Embed only the locales a site needs. Closed, not done: only `en` and `vi` are embedded already, `vi` is 0.4%.

## Not recommended

A server-plugin runtime (plugins with Worker code). It would let comments, stats and webhooks "move", but it adds a sandbox, a permission model and an upgrade contract for code nobody reviews, against the principle that a plugin costs nothing when off.
