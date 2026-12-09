# The media clean runs in the CLI, not the Worker (2026-12-09, #617)

`blog media clean` used to drive five Worker routes (`/api/v1/media/clean/*`) with a one-hour
`media_clean` token it minted and revoked (2026-12-06-clean-existing-media, "The CLI's token").
That was a batch job living in the server: about 1,300 lines of Worker Rust and its tests, a token
scope, a Ctrl-C handler and a site client, for work only the CLI ever starts. The CLI already
talks to D1 and R2 through Cloudflare's REST API for backup, restore and the orphan sweep, so the
clean moved there. The rules of 2026-12-06 (what a batch rewrites, its guards, the trash and
discard ages, the caps, the estimate) are unchanged; only where they run and how a failure is
caught changed.

## What moved

- Stage, commit, undo, trash and discard: `crates/cli/src/media_clean/` (`sql.rs` holds the batch
  SQL with its SQLite tests, `stage.rs`, `commit.rs`, `sweep.rs`, `r2.rs`). The run is
  `media_clean_run.rs`.
- The Worker keeps the anonymity setting, the store's write gates and one read for the admin:
  `GET /api/v1/media/uncleaned`, answering `{left}` (it replaces `/media/clean/status`, whose other fields
  only the CLI used). The five routes, `d1/media_clean.rs` and their worker-tests are gone.
- No token: the run uses the site folder's Cloudflare token, as every other `blog` command does.
  `TokenScope::MediaClean` stays in the model so old `api_tokens` rows parse; nothing mints it and
  it reaches no route. The `ctrlc` dependency and `Client::duplicate` are gone with it.
- The log row each commit wrote is now a statement of the batch itself (`media.clean`, request id
  `cli-media-clean-<run>`, the owner `--login` names, else the only active owner).

## A batch that fails partway

A Worker `DB.batch()` is one transaction. D1's REST `/query` with several statements is not
documented as one (`crates/cli/src/d1.rs` says so). On the throwaway-site drill of 2026-12-09 it
acted as one: a three-insert batch whose last insert failed left no row, and a clean whose final
log insert was forced to fail left every row, post and queue as it was. That is observed, not
promised, and a request can still fail after D1 ran it (a lost reply). So:

- The batch's last statement is the log row, guarded like the rest: present means the batch ran to
  its end.
- After a failed request the CLI reads that row and how many rows hold the run (`AFTER_SQL`).
  Landed: done. None held: the first statement did not run, nothing changed, the error stands.
  Anything else: `recover_sql` (the undo plus moving rows back), which restores any prefix of the
  batch and is a no-op when run twice. The SQLite tests run it after every prefix.
- If the recovery fails too, the run stops with `media_clean.unrecovered`, naming the run, the
  items and the old keys. Old keys enter the trash queue only after every rewrite of the batch, so
  no later trash deletes a file text still names. The way back is the backup the run took.

Left open: a process killed between a partial batch and its recovery (SIGKILL, power cut) leaves
that batch partial, and a re-run does not find it (the old values were in the request, not in D1).
The backup is the way back, as above.

## Behaviour that changed

- An item deleted between stage and commit is dropped as a conflict (the Worker answered 404 and
  stopped the batch).
- A staged copy is checked by size and R2's etag after the put; the REST put has no SHA-256 check,
  so a size's hash in its key is computed by the CLI only.
- Existence checks are a list with `prefix = key` (the REST API has no HEAD).
- Commits no longer count against the Worker's `api.daily_write_limit` (that limit guards the
  Worker's own writes); D1's daily row limit and the upload cap still stop the run, as before.
- The estimate counts D1 rows written too, against the plan's day (100,000 on Free), rounded up
  from the drill. These writes go to D1 directly, so the Worker's `rate_counts.day_rows` never
  sees them: on a day with a clean, the admin's "spent today" (#631) undercounts by that much.
- The log row's `actor_id` is the owner, as the route's `Principal::event` wrote it.
- The old routes answer 410 `media.clean_update_blog` (`no_route` in `api/v1/mod.rs`), not a
  bare 404: a `blog` older than 0.1.2 prints only the code, so the code says to update.
- The trash deletes key by key (the REST API has no multi-key delete); each failed key stays queued.
