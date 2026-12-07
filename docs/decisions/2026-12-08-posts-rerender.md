# Re-rendering saved posts

Issue #491. Posts are rendered when saved (ARCHITECTURE, Free-plan rules), so a renderer change
(line numbers on code blocks, table header scope) reaches an old post only at its next edit.

## Decision

- `blog posts rerender [--dry-run]` in the CLI. It renders each post's stored Markdown locally
  with `plumblog_markdown::stored`, the one function the Worker's save path also calls, and
  writes D1 through the REST API like the excerpt backfill. No new Worker route or wasm.
- It refuses (`rerender.release_mismatch`) unless `site.local.toml` says the site serves this
  `blog`'s release: deploys now record `release`, and a code rollback after the last deploy
  makes it unknown. Otherwise posts written here could differ from what the site writes on save.
- Written only when the HTML, table of contents, word count, reading time or (automatic only)
  excerpt differ; the search row only when the visible text differs. Compare-and-set on the
  version read, and no version, `updated_at`, revision, feed entry or webhook: the author changed
  nothing, and an edit made meanwhile wins. One content version bump at the end.
- A post whose new HTML would reference other media is left alone and named: `post_media`
  follows the HTML on a save, and a re-render must not change what blocks a media deletion.
- No marker for "HTML not from this renderer". Every write path renders the post's own Markdown
  (the API takes Markdown only, import converts HTML to Markdown and the renderer drops raw
  HTML, restore brings back HTML an earlier plumblog rendered from that Markdown). A test pins
  that raw HTML left in Markdown stays dropped.
- Budget: a run spends at most half the plan's daily D1 rows written (50,000 on Free), so
  comments and saves keep the rest, then stops and says to run it again after 00:00 UTC.
  Rows already done read as unchanged, so the next run carries on with no state kept.

## Cost

One read per 100 posts and one batch write per 100 posts that changed. A post costs 1 row when
only markup changed (line numbers: the text is the same) and about 27 when its search text
changed too (FTS5 rewrites its index rows; measured on a copy of the demo backup, the guess is
30 until a run has measured its own). Worst case, every post's text changed:

| Posts | Requests | Rows written | Free plan |
|---|---|---|---|
| 1.7k | 35 | 46k | 1 run |
| 8.5k | 37 to 98 a day | 263k | 6 runs, one a day |
| 15k | 35 to 161 a day | 465k | 10 runs, one a day |

Each run rereads every post (8.5k rows read; Free allows 5M a day). `--dry-run` prints the
estimate and the number of runs before anything is written.

## Rejected

- A Worker endpoint that re-renders: a new route and wasm on every cold start for a rare job,
  and the 50-subrequest cap would need batching across requests anyway.
- A marker column for the renderer version: one more migration for a case no write path creates.
- Bumping `version` or `updated_at`: open editors would see a conflict and feeds would show
  every post as updated.
- Keeping the last id between days: rereading is cheap and survives edits, restores and a
  changed renderer between runs.
