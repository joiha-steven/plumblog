# Loops across exact and folder redirects

Issue #502. Each write checked loops within its own kind: exact rows walk exact rows, folder
rules check other folder rules. A mix could still loop: `/c` -> `/a/x` with `/a/*` -> `/c`.

## Decision

- Both writes walk both kinds (`crates/worker/src/api/v1/redirect_cycle.rs`): from the new
  target, an exact chain as the reader collapses it, else the deepest folder rule of that path
  (`plumblog_store::folder_hop`), and refuse `redirect.loop` when the walk reaches the new
  exact row's `from`, or a path under the new folder rule. 12 hops at most, then refused too.
- A folder rule with a kept rest (`/a/*` -> `/b/*`) is not walked: its targets depend on the
  path, `folder_conflict` already keeps it out of other rules' folders, and an exact row that
  closes a loop through it is refused when that row is written.
- The walk ignores whether a path is a live page, so a loop that a page breaks today is
  still refused: deleting that page later would open it.
- Cost: one folder-rule list read on an exact write, plus one lookup per hop (usually one or
  two). Reads only; the reader is unchanged.

## Rejected

- Checking on read: every 404 would pay lookups and the reader's wasm would grow.
- The same walk in `blog restore`: a backup's rows were checked when written; a hand-edited
  one is the edge #450 already covers for folder rules alone.
