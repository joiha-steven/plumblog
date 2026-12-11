# Deploy and restore name `blog posts rerender`; no self-healing

Date: 2026-12-11. Found in the 0.1.2 upgrade drill.
Status: Accepted

**Problem.** After an upgrade, and after restoring an older backup, saved posts keep the HTML an
older renderer stored. `blog posts rerender` fixes it, but nothing told the owner to run it.

**Decision.** `blog deploy` (after the site is switched) and `blog restore` (after the import)
read the first 500 posts (5 reads, `rerender::HINT_BATCHES`) and compare them with this
renderer, writing nothing. If any would change, one line says how many and names
`blog posts rerender`. If the read fails, one line says so and names `--dry-run`. A deploy or a
restore never fails because of the hint.

**Not chosen: the Worker or the cron heals stored posts by itself.**
- Free gives a request 10 ms of CPU; rendering a long post plus its search text is a large
  part of that, so a cron could only do a post or two a run.
- Each healed post writes about 30 D1 rows (the search index), from the 100,000 rows a day
  the plan allows, shared with comments and saves. A 1.7k-post blog would take days of
  background writes the owner never asked for.
- It needs a stored render version per post: a migration, with the cost of its drill, to
  replace one printed line.
- The existing decision (2026-12-08-posts-rerender) keeps the run in the owner's hands, where
  the daily budget and the "media changed" posts are visible.

**Cost.** Five D1 reads of 100 rows each, run once per deploy or restore. A renderer change
shows in the first posts, so a sample answers yes or no; the full count is `--dry-run`.
