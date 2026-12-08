# Content version moved by triggers; scheduled posts publish on a reader request

Date: 2026-12-09. Migration 0039. Section: Storage, Platform (Scheduled jobs).

## Context

Every reader page is cached under `site.content_version`. Each write path bumped it by hand, in
its own batch. A path that forgot (a new route, an MCP tool, a CLI command) left readers on the old
page until some other edit, and nothing checked it. Scheduled posts went live only on the
`*/10` cron, up to ten minutes late.

## Decision

- SQLite triggers bump the version inside the statement that changes a row readers can see; the
  manual bumps are gone (the CLI and the package activation keep theirs: they may run against a
  database whose migrations lag, and the site trigger skips a statement that bumped itself).
- Rules live in one Rust table (`d1/version_rules.rs`) that generates the trigger SQL; a test
  checks the migrations hold exactly that SQL. Every table is a reader table with a rule or a
  hidden table with a reason; every column of a reader table is watched or ignored. A new table,
  column or write route fails a test until it is classified.
- One bump per statement where SQLite allows it: SQLite has no statement-level triggers, so
  `site.version_mark` stores `total_changes()+1` and the time; a row bumps only if something was
  written since the last bump. The time part covers a fresh connection whose counter restarts.
- `site.next_due_at` holds the earliest scheduled time (triggers on `posts`). The JS entry reads it
  with the version; past it, the request goes to the wasm, which runs the cron's bounded,
  version-guarded publish job, then reads the version. The cron stays as the backstop.

## Why not

- A bump per row everywhere: a title edit on 1,000 posts would write 1,000 extra rows (D1 Free:
  100k a day). It remains for rows whose other triggers write too (tag and media links, through
  their counters): no SQL value tells a trigger that the next row is still the same statement,
  and remembering one costs the same write. A merge of a tag on 15k posts writes 14.8k more rows
  (59.3k before); typical tags hold tens of posts.
- A Worker-side wrapper that bumps on every write: the CLI and SQL consoles bypass it.
- Publishing from search or API requests: only page views; search reads no page cache.

## Consequences

- An older Worker on the new schema bumps twice per save: harmless.
- Rows written per save change by at most one row per statement (numbers in the PR).
- D1 replicas: if the Sessions API is ever used, the page must read the version and data from
  one session bookmark, or a replica could pair a new version with old data.
