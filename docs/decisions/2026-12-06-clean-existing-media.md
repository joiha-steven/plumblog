# Cleaning existing media (anonymity mode, part A: the Worker routes)

> Since 2026-12-09 the work below runs in the CLI, not the Worker, and there is no token
> (2026-12-09-media-clean-cli.md). The rules still hold; the routes, the token and Ctrl-C revoke
> are gone.

Decided 2026-12-06 for anonymity mode (2026-12-05-anonymity-mode.md): an item uploaded while the mode
was off keeps its metadata and the file name it had on the owner's device, in R2 and in every URL that
names it. This adds the Worker side of cleaning one item; the CLI and the admin screen are later
parts.

## Shape

Four owner routes (`settings.manage`), each 409 `media.anonymity_off` unless the mode is on:
`POST /api/v1/media/{id}/clean/stage`, `POST /api/v1/media/clean/commit`, `.../clean/discard` and
`.../clean/trash` (crates/worker/src/api/v1/media_clean.rs, crates/worker/src/d1/media_clean.rs).

- Stage copies one part per call (the original, or one size), stripped with `Mode::All`, to a new key;
  a size is hashed and put with R2's SHA-256 check (its key and `variants_json` carry the hash), the
  original is never hashed in the Worker (see Limits) and is identified by the etag R2 computes on
  the put. One part per call because the Free plan gives a request 10 ms CPU and 50
  subrequests: a 20 MiB original plus eight sizes in one request would pass both. A staged copy is
  stored bytes, so it reserves its size against the daily upload cap like an upload (refused with
  429 `media.daily_quota` before anything is written; given back if the put fails).
- Cleaned copies live under their own prefix, `media-clean/<22 base64url>/<16 hex>.<ext>` (sizes
  `...-<width>-<sha256>.<ext>`), which is also their final place: R2 cannot rename, so commit points the
  row at them instead of copying them back under `media/`. The prefix tells a staged copy from a live
  original by its key alone, so discard can refuse every `media/` key without a lookup. Each part has its
  own random folder (a size is staged without knowing where its original went); the stem ties them.
- Commit takes a batch: `items`, each `{id, stem, original, variants}`, at most 6 items and 18 staged
  files (originals plus sizes) in all, else 413 `media.clean_too_many` (`limit_items`, `items`,
  `limit_objects`, `objects`) before
  any read (see Answers and budgets). It reads every row in one query, checks each body against its
  row (stem, type, width and hash in each key, one entry per size in order; each item once, each its
  own stem), that no item uses the keys, and HEADs each copy (size must match, and a size's stored
  SHA-256 or the original's etag; no re-hash). The row's `sha256` becomes NULL: upload dedupe
  (`find_media_by_sha256`, its only reader) matches a known hash only, and NULLs never collide in
  the unique `(uploaded_by, sha256, stripped)` index, so a re-upload of the old photo is a new item. Then one
  D1 batch for all items: one row update per item, each guarded by its old key and old
  `variants_json`, each writing the same random per-commit value into `media.clean_run`. If any of
  them changed nothing (its race lost, even to a commit with the same body, which is why the guard
  is not "the row holds the new key"; a size added since staging; the row gone), the next statement
  puts the rows that did move back on their old state (their old `clean_run` too), and every other
  statement runs only while every row of the batch holds the run (a count by primary key, `CROSS
  JOIN` so the planner cannot scan `media`). So the batch is all or nothing: 409
  `media.clean_conflict`, nothing changed for any item, and every error after the body's shape
  carries `media_id`, the item at fault. The old keys go into `media_trash` (migration 0029, with
  each item's id) in that batch.
- After the batch the commit HEADs every new copy again. A discard may have deleted one between the
  first HEADs and the batch (no row named them yet): then an undo batch, guarded by the same run, puts
  every name of every item back, removes the run's trash rows and last moves every row back to its
  old keys, which still exist; nothing is deleted and the answer is 409 `media.clean_conflict` naming
  the item whose copy went. That last statement's count is read once, before it moves a row (SQLite
  evaluates an uncorrelated subquery once; a unit test checks it with two items). The commit clears
  each row's hash, so an upload of the same bytes may meanwhile store a row with the same (uploader,
  sha256, stripped); the undo and the revert then put the row back with no hash (only its dedupe is
  lost) instead of failing the UNIQUE index and leaving posts on missing copies.
- Commit deletes no object: `old_keys_left` lists the old keys it queued, and the client calls the
  trash route after (one place deletes old objects, so commits can be batched). The same commit
  sent again (its answer was lost after the batch) finds each row already on exactly its keys,
  skips those items and answers 200, listing none (a batch lands whole or not at all, so a resend
  finds all or none of its items done).
- A size added while a clean commits: `POST /api/v1/media/{id}/variants` now swaps `variants_json`
  only while the row still has the `r2_key` it read (`replace_media_variants_at`); otherwise it deletes
  its object and answers 409 `media.clean_conflict` (add it again). Before, its retry appended an entry
  named after the old original into the cleaned row, bringing the real name back.
- What marks a row clean: `media.stripped` (migration 0029, `INTEGER NOT NULL DEFAULT 0`), written by
  the server only, never guessed from a file name (a random-looking name can be a camera's, and a
  false "clean" would leave GPS in an old photo with no warning). It becomes 1 in the insert of an
  upload stripped with `Mode::All` (the mode on) and in the commit's row update (every staged copy
  was stripped with `Mode::All`); the revert and the undo put each row's old value back. A size
  added while the mode is off sets it to 0 (one file the row names may carry metadata again); one
  added while on leaves it as it was (a clean size does not make the original clean). The store's
  plain `replace_media_variants`, which knows nothing of how the size was made, sets 0. No
  backfill: nothing on record proves an old file was stripped, so every existing row is 0, uploads
  already made under the mode included; those are cleaned again, a redundant copy and no harm.
  Stage and the status read use it (see "Already clean" below). Upload dedupe uses it too: while
  the mode is on, a `sha256` match answers only a row with `stripped = 1`; a row stored while off
  (real name, camera EXIF) is skipped and the upload is stripped into a new row. Bytes with
  nothing to strip keep their hash, so that copy and the row stored while off share (uploader,
  `sha256`): 0029 rebuilds the unique index as `(uploaded_by, sha256, stripped)`, so both keep
  their real hash and a retry while on dedupes to the stripped copy (one row, one object). Before,
  the copy was stored without `sha256` and every retry made another row and object. While off, a
  match answers either row, a stripped one first (it holds less). A row that loses the mark (a size
  added while off) drops its `sha256` in the same update, so it never collides with its twin; such
  an item is no longer deduped. The insert race keeps its rule: only a row with the same `stripped`
  collides, the loser looks the winner up by it and answers it, or 409 if it is gone.
- The order keeps every post showing an image: before the batch every reference names the old objects,
  which exist; after it the new ones, which were HEADed first; the old objects go only after.
- Trash waits two minutes. Without it a discard and a commit could lose both files: a discard
  HEADs the new copies (old enough, no row names them yet) and reads the references, the commit's
  batch lands, trash HEADs the item's files (the new copies, still there), the discard deletes the
  new copies, trash deletes the old ones. The commit's own HEADs after its batch catch the discard
  and undo the commit, but only while the commit runs. So trash takes only keys queued at least
  `TRASH_MIN_AGE_MS` (2 minutes, `media_trash.at` is ms) ago, longer than a commit or discard
  request can live (a D1 query stops at 30 s, the rest is a few dozen subrequests): by then the
  discard's delete has landed and the commit has looked again, and trash finds the missing file
  and keeps the old one. Younger keys stay and are listed in the answer's `young`; `more` still
  means "call again now", so a client does not spin on keys it must wait for.
- Trash never deletes a file in use. It reads queued keys by item with each item's current `r2_key`
  and `variants_json`, and HEADs every key those items use now (whole items while the HEADs fit 36);
  one missing deletes nothing: 409 `media.clean_missing`, the item and key in the log, since the old
  file may then be the only copy (a commit whose copies went and whose undo has not run, or any loss).
  Its read never lists a key any row names, as `r2_key` or as a size in `variants_json` (the live
  keys are built in one pass over `media`; an unreadable `variants_json` fails the read, so nothing
  goes on a guess).
- Discard deletes only `media-clean/` keys whose R2 upload time is at least five minutes old (`young`
  lists the others; at most 30 keys a call, one HEAD each) and that no row names, by key or by their
  16-hex stem in any row's `r2_key` or `variants_json` (`in_use`). The references are read after the
  HEADs, right before the delete: the five minutes count from the stage, so a slow commit can land
  while a discard runs, and its row then names the copies. A spare copy of a committed run (a size
  staged twice) shares the stem and is kept too: it holds no metadata, and stays until deleted by hand.
  Neither route can reach a live original.
- Answers and budgets: stage answers `{clean, key, bytes, sha256, etag, stem}` (`sha256` null for the
  original; `clean: true`, nothing copied, when the row is already clean, see "Already clean"
  below); the original picks the stem, a size sends it. Commit takes each item's
  original as `{key, bytes, etag}` and each size as `{index, key, bytes, sha256}`. Trash deletes up to
  100 keys a call (`more` says call again; `young` lists keys to retry after two minutes). Discard and trash each make one R2 `delete_multiple`.
- The commit's size is counted in files, not items, because each file costs two HEADs and the Free
  plan allows 50 subrequests a request: 18 files (`MAX_CLEAN_COMMIT_OBJECTS` in
  crates/model/src/api.rs) are 36 HEADs; with 3 reads (the mode, the rows, the keys in use), the
  batch, the log entry and a possible undo batch that is 42 of its own, about 46 with the principal
  and the write counter. An item with all 8 sizes is 9 files, so the worst case is 2 items a
  commit; originals without sizes, 6 (the item cap below, which time sets, not subrequests). A batch
  of 18 files binds at most 59 parameters a statement (D1
  allows 100). Discard costs about 37 (3 reads, 30 HEADs, the delete); trash about 42 (2 reads, 36
  HEADs, the delete, one D1 delete).
- `GET /api/v1/media/clean/status` answers `{left, objects_left, rows_per_batch, trash_queued}` in one
  D1 query, for a client's estimate and resume. By default it is cheap (a settings screen calls it):
  one pass over `media` plus the `media_trash` count, `rows_per_batch` null. `?cost=true` adds the
  COUNTs described below. `left` counts rows not
  yet clean (see "Already clean" below) and `objects_left` their files (originals plus sizes), both from one scan of
  `media`.
  `rows_per_batch` is, for one batch, the COUNT of every table a commit scans in full (`posts`,
  `revisions`, `posts_fts`, `comments`, `users`, `series`, `extension_options`, pending
  `webhook_deliveries`) plus what the commit reads besides: 25 fixed, 3 an item, 22 a post that
  shows the item (`post_media`: the post, its search row and revisions) and 1 a file. A batch
  is what the client packs: at most 6 items, and `18 * left / objects_left` items by the file cap.
  The scans are the table's own "rows read per batch" below without the per-item keyed reads
  (those are in the per-item parts). A post that only links an item is not counted (finding it
  needs a scan), so such a site can read more than the estimate. The parts are rounded up from
  D1's own `d1_rows_read`; a worker test commits batches on a small and a 50-post site, with 3
  posts to an image, and with 9-file items, and holds the estimate between 1x and 1.5x of the
  real count. Local D1 counts like Cloudflare for these statements; a real-D1 drill read less
  than the estimate, never more.
  `trash_queued` counts `media_trash`. Each COUNT reads its table, so a `cost=true` call
  costs about one commit's rows plus `media` and `media_trash`: ask it once per run, not per batch.
- Already clean: the row's `stripped` is 1, nothing else; the status counts `stripped = 0` (no
  index: one scan of `media`, which the status read made already). A file name proves nothing (an
  old photo named with 16 hex characters keeps its GPS), so the key's shape is never read. Stage
  answers `clean: true` for a row with 1 and writes nothing; a row with 0 is always copied, even
  when nothing is left to strip (the copy also drops the file name) and even with a key under
  `media-clean/` (a commit sets 1, so only a size added while the mode is off leads there, and
  then the whole row is copied again). Uploads made under the mode before migration 0029 read 0
  and get cleaned again: a redundant copy, no harm.
- No separate revisions sweep: the commit rewrites every revision of every post (and of posts that
  no longer use the item) in its own batch, so nothing is left for a later pass.

## Where a media path can be stored, and what commit does with it

Every store is matched by its text holding `/media/<id>/`, not by `post_media`: that table lists only
images a post shows, so a post that merely links the file (a Markdown link, an absolute
`https://<site>/media/<id>/<name>`, a raw `<a href>`) would keep a name that 404s. Each old file name
(original and every size) is replaced as the path `/media/<id>/<name>`, longest first, so an absolute
URL is rewritten too and another item's `/media/<other id>/` never is.

Longest first only orders old paths among themselves. The REPLACEs are chained, so an old path
inside a new one is rewritten again: an item named `1` (all hex, no extension, possible through the
API) whose new stem starts with `1` would get `/media/7/1f3a...-640-<sha>.webp` turned into
`/media/7/1f3a....jpgf3a...-640-<sha>.webp`, a broken link (and the undo has the mirror case, a new
path inside an old one). So the stage of an original rolls its stem again while an old name of the
item starts it or starts with it (at most 8 tries, then 500 and nothing written; one in 16 for a
one-character name), and the commit, where the pairs are built, refuses any batch in which an old
path is inside a new one or a new one inside an old one: 400 `input.invalid` on `stem`, `media_id`
set, before any HEAD, nothing changed (`path_clash` in crates/worker/src/d1/media_clean.rs). A batch has one statement per
store: its WHERE ORs the `/media/<id>/` of every item (behind one search for `/media/` when there are
several, so a text naming no media costs one search), its SET chains REPLACE over every item's pairs.
The undo runs the same statements with the pairs swapped, so it selects the same rows.

Rewritten, in the commit's guarded batch (and its undo):

- `posts.markdown`, `posts.html`, `posts.excerpt` of any post whose text holds the path; its `version`
  moves only when a name actually changed, so an open editor's next save is the usual conflict.
- `revisions.markdown`, every revision (also of posts that no longer use the item).
- `posts_fts.body` (the search text; an absolute URL typed in a post is in it).
- `comments.body` and `comments.body_html`.
- `users.bio`, `series.description`.
- `webhook_deliveries.payload` of deliveries still to be sent (`next_at_ms IS NOT NULL`, read through
  the `webhook_deliveries_due` index). A retry then signs different bytes under the same `webhook-id`
  (`msg_id`): a receiver that deduplicates by id and compares bodies sees a changed body. Finished
  deliveries are history and keep the old name.
- `settings` `site_icon` and `site_image`, `extension_options.value_json` (any row).

Checked and not rewritten: `posts.cover_media_id` (an id; the reader builds the URL from the row);
`posts.toc_json` (heading text and anchors); `redirects.to_path` and `webhooks.url` (a redirect to a
media file or a webhook URL naming one would keep the old name and 404); other `settings` rows
(`site_icon`/`site_image` are the only ones the reader treats as media); `listing`, `tag_listing` and
counts (ids, no paths); `system_log` (history, not rewritten: anonymity mode deletes entries older
than 7 days, so one naming an old path is gone within a week).

## Cost of the rewrite

The text match cannot use an index, so each commit reads every row of `posts`, `revisions`,
`posts_fts`, `comments`, `users`, `series` and `extension_options` (EXPLAIN QUERY PLAN: SCAN for each;
`settings` by key, webhooks by index, `media` by primary key only). D1 bills rows read, and a batch
reads them once for all its items, so the cost per image falls with the batch size.
`commit_at_scale` (ignored test, in-memory SQLite on the build machine; two revisions, one search row
and one comment per post; every post shows an image of its own; each item named by six posts, three
only by link; rows read from table sizes and the plans, matching SQLite's full-scan count plus the
search table):

| posts | batch | ms (0.5 KB / 6 KB bodies) | rows read per batch | rows per 1,000 images | days of Free quota (5M/day) per 1,000 images |
|---|---|---|---|---|---|
| 1,700 | 1 item, 8 sizes | 28 / 158 | 8,521 | 8.5M | 1.7 |
| 1,700 | 2 items, 8 sizes each | 55 / 438 | 8,538 | 4.3M | 0.9 |
| 1,700 | 6 originals | 101 / 1,001 | 8,626 | 1.4M | 0.3 |
| 8,500 | 1 item, 8 sizes | 86 / 743 | 42,521 | 42.5M | 8.5 |
| 8,500 | 2 items, 8 sizes each | 229 / 2,129 | 42,538 | 21.3M | 4.3 |
| 8,500 | 6 originals | 460 / 4,862 | 42,626 | 7.1M | 1.4 |
| 15,000 | 1 item, 8 sizes | 163 / 1,483 | 75,021 | 75.0M | 15.0 |
| 15,000 | 2 items, 8 sizes each | 372 / 3,899 | 75,038 | 37.5M | 7.5 |
| 15,000 | 6 originals | 799 / 8,578 | 75,126 | 12.5M | 2.5 |

An undo reads as much again (only after a lost race). Time grows with the items (one search per item
per text): 18 items at 15k posts with 6 KB bodies took 25 s here, near D1's 30 s limit for a query,
and D1 serves nothing else while the batch runs. So a commit also takes at most 6 items
(`MAX_CLEAN_COMMIT_ITEMS`, enforced by the Worker with the same 413): 8.6 s in the same case. A
client that grew the batch while commits stayed quick would add a failure mode for little gain. Paid plans include 25 billion rows a month, so there it is time, not money.

## Limits, said plainly

- Copies already cached by browsers, CDNs, feed readers or web archives cannot be recalled; the old
  URLs answer 404 from the commit on (they were served `immutable` for a year).
- An editor's local unsaved copy may hold the old name; its save is refused as stale (version moved),
  but a copy pasted back by hand would point at a 404.
- Staged copies of an interrupted run stay in R2 until discarded; a stage whose answer was lost leaves a
  copy whose key the client never learned (only an R2 listing finds it).
- A loser's copies can be discarded only five minutes after they were staged (send them again then).
- `media_trash` rows hold old keys (real file names) until deleted, at least two minutes after the
  commit (a client calls trash again once `young` is not empty).
- No SHA-256 of an original in the Worker: on the build machine a 20 MiB JPEG took 81 ms in pure Rust
  against the Free plan's 10 ms CPU. Only sizes (small) are hashed. `scripts/perf`
  (`clean_stage_perf_largest_original`) now times the strip alone: about 2 ms natively for 20 MiB.
  Wasm runs the strip about 2-3 times slower and the body is copied in and out of wasm memory, so a
  stage of an original of many MiB may still be near the limit; to be measured on the demo before the
  admin flow ships.
- A discard reads references just before its one delete call; a commit whose batch and re-HEAD both
  land inside that gap (one subrequest) would point at a copy deleted after it looked. The trash route
  then refuses to delete the old files of that item (its current file is missing), so they stay to
  put back by hand.

## The CLI's token

`blog media clean` calls the five routes above through the site's API, the first `blog` command
that does (every other one talks to Cloudflare's API directly). It needs a token, and a general
owner token would be far more than it uses: a leak would hand over the whole site.

- **Scope `media_clean`** (migration 0030 rebuilds `api_tokens` for the CHECK, copying every row
  and recreating the 0027 anonymity trigger). It reaches only `api::MEDIA_CLEAN_ROUTES`, and only
  while its user is an owner. Everything else answers 403: plain reads (`GET /api/v1/posts`, the
  media list, `me`), other owner routes, the anonymity switch, `/api/auth/*`, and MCP tools other
  than these five. One place enforces it: `Principal::user()` refuses the scope, so a route that
  needs a caller cannot accept it by accident; the five routes ask `media_clean_user()` instead.
  The admin and `blog token create` cannot mint it (`TokenScope::grantable`).
- **Minted by the run, through `blog token`'s own SQL** (the guarded insert and its log row), for
  the only active owner, expiring in one hour.
- **Revoked when the run ends**: done or error (a drop guard and the normal end); a panic (the
  panic hook: release builds set `panic = "abort"`, so no destructor runs, but hooks do); Ctrl-C,
  SIGTERM and SIGHUP, so closing the terminal tab too (a `ctrlc` handler with its `termination`
  feature revokes every live run's token, then exits 130). Not covered: SIGKILL, a power cut or a
  crash of the machine; that token lives out its hour. Exactly once: whichever path comes first
  revokes, under a lock held through the D1 request. While anonymity mode is on, the 0027
  trigger deletes the revoked row.
- **A failed revoke** prints `blog token revoke <id> --yes` with the id, never the secret; the
  token stops by itself within the hour.
- **The secret is in memory only**: never printed, logged, written to the folder or sent to
  Cloudflare (only its hash goes into D1). The site client sends it only over `https://` (a
  loopback override in tests), follows no redirect, and times out each call.

Left open: a Ctrl-C while the mint request itself is in flight cannot revoke a token whose id it
has not seen yet; that token lives out its hour.

The token cannot read the media list, and is not widened to: the CLI reads which items are left straight from D1 through the Cloudflare API, as every other `blog` command reads, and picks them with the same rule the status route counts with. The account page lists the token as "Image cleanup only" for its hour, never as Owner; it is never offered when creating a token.

## The CLI's run

`blog media clean [--yes] [--login <owner>]` (crates/cli/src/media_clean_run.rs) keeps no local
state, so a run cut short (Ctrl-C, a lost connection, a daily limit) is finished by running it again.

1. Refused (`media_clean.anonymity_off`, nothing minted) unless the `anonymity` setting is on.
2. Reads what is left from D1: media rows with `stripped = 0` (the server sets it, on uploads stripped
   in the mode and on a commit), with their sizes. None left: it still looks for what a run cut
   during its trash left, from D1 (`COUNT(*)` of `media_trash`) and R2 (`media-clean/` keys no row
   names), so no token is needed to look. Nothing there either: says so and exits 0 with no token
   and no backup. Otherwise it says "Finishing an earlier run: N old files and M spare copies to
   delete", stops there without `--yes`, and with it runs only steps 6 and 7. No estimate and no
   backup for that: trash deletes only old keys no row names, which the cut run's backup holds (it
   checked them before its first stage), and a new backup copies only files rows name, so it would
   hold none of them; discard deletes only copies no row uses.
3. Estimate, from one `?cost=true` status call (its token is revoked right after, as the backup may
   take long): images and files left, batches (greedy in id order within both caps, 6 items and 18
   files), D1 rows read by the batches (batches times `rows_per_batch`), then every other read of the
   run in one total with its breakdown: the backup (the dump reads every row of each table it writes,
   then the media pass reads `media` again), this estimate (one `COUNT(*)` per table, each reading
   its table; the `cost=true` call, about one batch; the read of what is left, one pass over
   `media`) and deleting the old files (each trash call, about 36 old keys, reads `media` twice and
   the queue; the discard reads `media` once). Days of the Free plan's 5,000,000 reads a day come
   from that total (rounded up; Paid includes 25 billion a month, so there it is time, not money), and days of the
   daily upload cap the copies take (the `upload_daily_bytes` setting, else the plan's default).
   Without `--yes` it stops there (`media_clean.unconfirmed`), as every other confirming command does.
4. `blog backup`'s own code (under the same lock), then its `manifest.json` must hold every file the
   run touches at the size D1 gave; otherwise it stops before any change
   (`media_clean.backup_mismatch`, naming the folder and the files).
5. A new one-hour token; it is swapped for a fresh one 50 minutes in. Per batch, each item's original
   is staged, then each size with its stem; `clean: true` drops the item, a 404 (deleted meanwhile)
   too. The commit is all or nothing: a 409 `media.clean_conflict` naming an item drops it and the
   rest is resent. `api.rate_limited` is waited out (`Retry-After`, else 60 s, three times).
6. Trash until done; while it answers `young`, the run sleeps until its last commit is two minutes
   (plus 5 s) old, then a full two minutes for keys others queued, at most five waits. Ctrl-C there
   still revokes, and a re-run finishes.
7. Last, one discard pass: this run's staged copies no commit took, plus every `media-clean/` object
   R2 lists that no row names (copies of an interrupted run), 30 keys a call. The Worker keeps copies
   younger than five minutes; the run says a later run removes them.
8. A daily limit (`media.daily_quota`, `store.daily_limit`, `api.daily_write_limit`) stops the run
   cleanly: `media_clean.stopped` with images cleaned and left, and when it resets (midnight
   UTC for the upload cap, D1's `resets_at` for its limit); exit 1 like every failure (the CLI has no separate code for "try later"). After an
   upload-cap stop the trash and discard still run; after the other two they would be refused too.
