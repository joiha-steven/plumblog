# Weekly backup plugin: the site backs itself up

Date: 2026-12-10. Issue #658 (option A).

`blog backup` needs the owner's computer. An owner who never runs it has no copy when a bad edit,
a lost laptop or a broken update hits. The bundled plugin `weekly-backup` (a switch and one option,
`keep`, 1-52, default 4) makes the site write its own copy of the database into its R2 bucket once
a week.

Why this plugin has server code: plugins are declarative (ARCHITECTURE, Plugins and options). Like
`stats`, the job lives in core (`crates/worker/js/backup-*.mjs`) and the plugin only switches it
on, so a site that never turns it on pays nothing beyond one subquery in the cron gate.

How:
- Same file as the CLI dump (`crates/cli/src/dump.rs`, ARCHITECTURE "The dump"): header with
  `-- source: weekly-backup plugin` and no Time Travel bookmark (the Worker has none), every
  `CREATE TABLE`, rows as `quote()` literals built by SQLite, long rows split into `UPDATE`s, the
  same tables without rows, `posts_fts` rows with their posts page, then indexes, views, triggers,
  `-- sequence` and `-- rows` lines and the end marker. One addition: the dump runs for hours, so
  a row may name a parent added after the parent's table was read. Right after the rows (before
  indexes and triggers, so no trigger fires) the file has `-- reconcile` and, per foreign key, a
  `DELETE` of children whose parent is missing, parents first. `-- rows` counts rows written, so a
  restore of such a copy may come out short; `blog restore` takes that as a warning. The job's own
  state row (`settings.weekly_backup`) is not copied: restored, it would resume a finished run and
  write over its parts. `blog backup` skips it too, and `blog restore` deletes it with the other
  reset settings, for a dump made before that.
- Where: `_plumblog/backups/<run>/part-NNNNN.sql` and `manifest.json`, written last (`run` is
  the UTC start time). A run with no manifest is never a backup.
- When: the JS cron gate reads the switch and the state in its one D1 query. A backup starts
  after 03:20 UTC, 7 UTC days after the last good one, and steps only in cron runs where the wasm
  does not run, so the two budgets never add up. Each run uses at most 40 subrequests, the gate's
  included, and reads at most 512 KiB of SQL (plus 256 bytes per row) to stay near 5 ms of CPU.
- State: the internal setting `weekly_backup` (never listed or written by the API, never moving
  the content version: migration 0044), written by compare-and-set, so two overlapping runs
  cannot both move it. Each part is put, then the state moves past it: a run that dies anywhere
  resumes after the last saved part.
- Verify: every part is read back, its SHA-256 compared with the one recorded at put, its INSERT
  rows counted with a quote-aware scan and compared with the rows written, the trailer checked.
- Failure: a failed run is retried by the next one; three in a row, or a failed check, abandon the
  backup (objects deleted, `last_error`, a system log row `backup.failed`), and the next try is the
  next day. A run that cannot read the state, start a backup or record a failure sets `last_error`
  (`backup.read_failed`, `backup.start_failed`, `backup.run_failed`) where it can and writes one
  `backup.failed` log row a UTC day even when the state cannot be written. Turning the plugin off
  mid-backup deletes the unfinished copy.
- Retention: after each good backup, the newest `keep` with a manifest stay; others go, and so does
  any unfinished run over 2 days old.

What a restore gives: one copy is spread over 1 to 4 days at 15,000 posts on the Free plan (the
table below), and writers keep working meanwhile. Each table is as of the cron runs that read it,
not one instant: a post edited after `posts` was read comes back as it was; a post added after it
is missing, and its tag links, comments or media links, read later, are dropped by the reconcile
DELETEs; a post deleted after it was read comes back, with whatever of its children were read
before the delete (their rows cascade away in D1 only after the read). Every foreign key holds
after the import, so the site works; counters and listings kept by triggers (tag counts, listing
rows) are as read, so they can be off by the posts changed during the copy; `blog restore`
rebuilds them after the import (its heals), as the end-to-end test
`the_jobs_own_copy_restores_through_the_command` shows on a copy the job itself made
(tools/worker-test/fixtures/site-backup/, written by `backup-dump.test.mjs` with `BLESS=1`; a
change to the dump format needs it written again). For the state of one minute, use Time Travel (7 days) or `blog backup` instead.
`backup-consistency.test.mjs` edits, deletes and adds posts, tags, tag links and comments between
cron runs, restores the copy, checks `PRAGMA foreign_key_check` and serves the restored site.

Measured (`node tools/worker-test/backup-drill.mjs`, in-process D1/R2 stand-ins, Node on an
M-series Mac; CPU is the job's own, SQLite's time taken out):

| 15,000 posts | SQL | Runs (10 min) | Calls per run, median / max | Part bytes, median | CPU per run, median / p95 / max |
|---|---|---|---|---|---|
| 1,500-char bodies | 52.8 MB | 184 (31 h) | 9 / 29 dump, 6 / 20 verify | 532 KB | 6.6 / 13.9 / 19.9 ms |
| 6,000-char bodies | 196 MB | 591 (99 h) | 9 / 29 dump, 6 / 17 verify | 531 KB | 5.9 / 10.7 / 19.4 ms |

Limits and follow-ups:
- The Free plan allows 10 ms CPU per run; the median fits, the slowest runs (first run, many
  small rows) go over and rely on Cloudflare's tolerance. Not measured on real Workers yet.
- A blog with very long posts takes days per copy. Fine for a weekly copy; not for daily.
- The copy is checked by reading it back, not by restoring it. Possible follow-up, needs the
  owner's OK: store a Cloudflare API token on the site so the job can restore each copy into a
  scratch D1 database and compare.
- Restoring (`blog restore --from-site-backup`) and the admin status are separate changes.
