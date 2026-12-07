# Folder redirects

Issue #450. A blog moved from WordPress had URL shapes plumblog lacks (`/category/<name>`,
`/blog/<slug>`), and only exact redirect rows existed: one row per old URL, which the owner
cannot list for links they never saw.

## Decision

- A `from` ending in `/*` is a folder rule, stored in its own table `redirect_prefixes`
  (migration 0034), not in `redirects`: exact rows keep their chain collapsing, both-spelling
  walk and loop checks unchanged, and folder rules never enter that walk.
- `to` ending in `/*` keeps the rest of the path; any other path takes the whole folder.
- The reader asks only on a would-be 404, after the exact row missed: one primary-key probe per
  folder of the request (at most 8), the deepest wins. A page or an exact row always comes first.
- At most 50 rules, counted in the write, so an edit checks the whole set for loops in memory.
- Loops: a write refuses a rule whose every visitor lands in another rule's folder, and so does
  `blog restore` for a hand-edited backup, before writing. The reader does not check again (a
  second lookup was ~1.3 KB of worker wasm, paid on every cold start): one rule per request.
- Same routes, MCP tools and admin screen as exact rows: the list's first page carries
  `folders`. No new API surface for an AI or the owner to learn.
- Old image URLs stay exact rows (media paths carry ids, so no folder maps them).

## Rejected

- Folder rows inside `redirects`: the recursive walk and chain rewrite would treat `/tag/*` as a
  path; every exact-row invariant would need an exception.
- Pattern or regex rules: unbounded per-request cost and a syntax to explain; folders cover the
  import drill's cases.
- Following folder chains: needs a hop limit and per-hop queries for no real case.
