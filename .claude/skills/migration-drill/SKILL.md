---
name: migration-drill
description: Prove a D1 migration or trigger change is correct and cheap before it lands - run it on a copy of the latest demo backup, check idempotence, check query plans and time it at 1.7k/8.5k/15k posts, then on a throwaway Cloudflare site. Use for every new file in migrations/ and every change to SQL that runs per write.
---

# Migration drill

Why: #290's migration 0019 passed every test on the demo's few dozen posts, yet its fallback
lookups planned on `posts_by_date` and read every published post per row: 19.5 s and ~147M rows
at 8.5k posts, near D1's 30 s statement limit. Small data hides quadratic SQL. D1 runs no
ANALYZE, so the plan you get on a fresh SQLite is the plan D1 gets.

## 1. Number

`git fetch origin` and check `migrations/` on main and every open PR for the next number. Two
open PRs on the same number: whoever lands second renumbers. Say the number in the PR body.
Migrations apply by name; gaps are fine. The previous release's Worker serves the new schema
during an update: add, never drop, rename or tighten. `scripts/check-migrations-additive`
enforces it; a real exception is an entry in `tools/migrations-allow.json` saying why that Worker copes.

## 2. Real data: the demo backup copy

- Take the newest demo backup (skill `deploy-demo`, "Backup"). Work on a copy, locally. Never
  restore over the demo.
- Apply main's migrations, then yours, with the CLI's own apply path.
- Show the touched rows before and after (a small table in the PR body), and show that other
  tables are byte-identical.
- Run it again: it must write 0 rows and stay cheap. Cover junk values already stored: reset
  to the default and log, never fail the migration.

## 3. Plans: every statement, asserted

- `EXPLAIN QUERY PLAN` every statement the change adds: migration body, trigger bodies, CLI heal
  or backfill SQL, and Worker queries.
- A correlated subquery must SEARCH on the index you meant. If the planner picks another one,
  force yours (`INDEXED BY`) and say why in a comment.
- Pin it with a plan test (see `crates/cli/tests/listing/plan.rs`): the test must fail when the
  hint is removed. Prove that once, red.
- A per-row `NOT EXISTS`/`MIN` over a whole language or table is a blocker unless it is bounded.

## 4. Scale: time it

Seed synthetic posts on a scratch SQLite (migrations 0001..N-1 from main, then yours) and measure:

| Posts | Migration | Re-run | Add a language / option | One publish |
|---|---|---|---|---|
| 1.7k | | | | |
| 8.5k | | | | |
| 15k | | | | |

Report seconds and SQLite VM steps or rows read. Cost must grow linearly with posts; per-write
cost must stay flat. Put before and after in the PR body.

## 5. Real D1

For anything that rewrites or backfills rows, run it on a throwaway site (skill
`throwaway-site`) seeded with ~10k posts through `blog deploy`. Report the apply time, rows read
and written, and one publish's rows. Then delete every resource and show it is gone.

## 6. Budget guard

If a setting change can trigger a rebuild (adding a language, switching a mode), estimate
its reads and writes before running it. Refuse over the free daily limit with a plain message
(locale key, en+vi). Show the estimate against measured D1 numbers.

## Done

The PR body has the number, the backup-copy table, the re-run result, plan tests (with the red
proof), the scale table, the throwaway numbers and the cleanup. The reviewer reruns step 4.
