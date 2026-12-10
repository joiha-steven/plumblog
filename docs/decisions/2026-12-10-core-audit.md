# Core audit: what is not essential to a working blog (issue #616)

Status: Accepted (the audit is the record; no code moves until the owner decides each issue below)

A working blog needs: write and publish posts and pages, tags, media, the reader site (home, post, tag, search, feeds, sitemap), one owner sign-in, backup and restore. The AI surface (CLI, HTTP API, MCP) is the product's point and counts as core.

**The constraint that decides most verdicts:** plugins are declarative only (settings, HTML slots, browser JS/CSS, locales; `docs/architecture/plugins.md`). A plugin has no server code. So a feature with a Worker route, a D1 table or a cron step cannot move to a plugin today. Only the part that runs in the reader's browser can. The honest choices are: keep in core, move the browser half to a plugin, gate at build time, or build a server-plugin runtime (large, not recommended).

Sizes are lines of Rust/TS counted on 2026-12-10 (tests included). Per-feature wasm bytes are not measured: the whole Worker is about 4.25 MB raw, 1.66 MB gzip (budgets), and no tool here splits that by feature. Issue 1 below measures it first.

| Feature | Where now | Size (lines) | Verdict | Cost to move | Risk |
|---|---|---|---|---|---|
| Stats (collection, rollups, screen) | `worker/src/stats`, `admin/src/stats`, migration 0013, `plugins/stats` beacon | 3,266 + 612 | **Keep, already split**: the browser beacon is a plugin; the server half needs D1 and cron, so it stays. Off costs nothing but its wasm. | n/a | n/a |
| Comments | `crates/comments`, `worker/src/comments`, `admin/src/comments`, tables in migrations 0001 (`comments`, `comments_enabled`), 0004, 0039, 0041 | 1,082 + 2,353 + 756 | **Keep, off by default; gate at build time** (issue 2). Not needed for a blog; needs routes and tables, so no plugin. | Large: a cargo feature across worker, admin and CLI | Medium: tests and the upgrade path must cover both builds |
| Outgoing webhooks | `crates/webhook`, `worker/src/webhooks`, `api/v1/webhooks.rs`, `admin/src/webhooks`, migrations 0001 (`webhooks` table), 0003, 0035 | 2,642 + 818 + 317 + 628 | **Candidate for the same build gate** (issue 2). Useful to AI/automation owners, not to a blog. | Medium | Low-medium |
| Embedded default theme (Spring) | text files `include_str!`d into the wasm by `worker/build.rs` | about 41 KB raw per style, +2.2 KB gzip per new style (budgets) | **Move out of the wasm** (issue 3): every new style grows the Worker. | Medium: serve the bundle from assets or R2, load lazily | Medium: first render and the cache key must not regress |
| All seven locale files in the wasm | `locales/*.toml`, embedded | 23,870 lines, 1.7 MB source | **Load only the languages a site uses** (issue 4); `en` always. | Medium | Low-medium: a missing language must fall back to `en` |
| Package update check and one-click core update | `worker/src/package_updates`, `api/v1/update.rs`, `admin/src/update` | 1,489 + 238 | **Keep**: a self-hosted blog needs to update. | n/a | n/a |
| Typography engine | `crates/typography`, `render` | 2,566 | **Keep**: optional by design (decision 2026-12-07 core engines); not a plugin because themes call it at render time. | n/a | n/a |
| MCP server | `worker/src/api/mcp` | 928 | **Keep**: the AI surface is the product. | n/a | n/a |
| Feeds, sitemap, `llms.txt`, SEO | `render/src/feeds.rs`, `seo.rs` | about 900 | **Keep**: a reader and search engines expect them. | n/a | n/a |
| Redirects (rules, folders, prefixes) | `api/v1/redirects.rs`, `folder_redirects.rs`, `admin/src/redirects` | 209 + 156 + 242 | **Keep**: moving a site (WordPress imports) breaks without them. | n/a | n/a |
| Multilang, sections | model, store, reader | owner-decided | **Keep**: decisions 2026-12-10 and multilang. | n/a | n/a |
| Passkeys, invites, several users | `auth`, `api/passkey.rs`, `admin/src/users.ts` | 5,348 (auth crate) | **Keep**: a blog with more than one author needs them; one-owner mode already works with the first. | n/a | n/a |
| System log and anonymity mode | `crates/syslog`, `log-anonymity.md` | 1,726 | **Keep**: the AI debugs through the log; anonymity is an owner decision. | n/a | n/a |

## Opened issues (one per move worth doing)

1. #719: Measure wasm bytes per feature (twiggy or `cargo bloat`), so every later move has a real number. No code change.
2. #720: Build-time gate for comments and outgoing webhooks (cargo features, default on), so a site that never uses them ships a smaller Worker.
3. #721: Serve the bundled default theme from outside the wasm.
4. #722: Embed only the locales a site needs.

## Not recommended

A server-plugin runtime (plugins with Worker code). It would let comments, stats and webhooks "move", but it adds a sandbox, a permission model and an upgrade contract for code nobody reviews, against the principle that a plugin costs nothing when off.
