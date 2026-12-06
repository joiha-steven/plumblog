# Cleaning existing media (anonymity mode, part A: the Worker routes)

Decided 2026-12-06 for anonymity mode (2026-12-05-anonymity-mode.md): an item uploaded while the mode
was off keeps its metadata and the file name it had on the owner's device, in R2 and in every URL that
names it. This adds the Worker side of cleaning one item; the CLI and the admin screen are later
parts.

## Shape

Four owner routes (`settings.manage`), each 409 `media.anonymity_off` unless the mode is on:
`POST /api/v1/media/{id}/clean/stage`, `.../clean/commit`, `POST /api/v1/media/clean/discard` and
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
- Commit checks the body against the row (stem, type, width and hash in each key, one entry per size in
  order), that no item uses the keys, and HEADs each copy (size must match, and a size's stored
  SHA-256 or the original's etag; no re-hash). The row's `sha256` becomes NULL: upload dedupe
  (`find_media_by_sha256`, its only reader) matches a known hash only, and NULLs never collide in
  the unique `(uploaded_by, sha256)` index, so a re-upload of the old photo is a new item. Then one D1 batch: the row update first, guarded by the old key and the old `variants_json`,
  which also writes a random per-commit value into `media.clean_run`; every other statement runs only
  while the row holds that value. So a commit that lost a race, even to one with the same body (the
  row's new state would then match, which is why the guard is not "the row holds the new key"), or
  whose item got a new size since staging, changes nothing (409 `media.clean_conflict`). The old keys go
  into `media_trash` (migration 0029, with the item's id) in that batch.
- After the batch the commit HEADs the new copies again. A discard may have deleted them between the
  first HEADs and the batch (no row named them yet): then an undo batch, guarded by the same run, puts
  every name back, removes the run's trash rows and last moves the row back to its old keys, which
  still exist; nothing is deleted and the answer is 409 `media.clean_conflict`.
- Commit deletes no object: `old_keys_left` lists the old keys it queued, and the client calls the
  trash route after (one place deletes old objects, so commits can later be batched). The same commit
  sent again (its answer was lost after the batch) finds the row already on exactly its keys and
  answers 200, listing none.
- A size added while a clean commits: `POST /api/v1/media/{id}/variants` now swaps `variants_json`
  only while the row still has the `r2_key` it read (`replace_media_variants_at`); otherwise it deletes
  its object and answers 409 `media.clean_conflict` (add it again). Before, its retry appended an entry
  named after the old original into the cleaned row, bringing the real name back.
- The order keeps every post showing an image: before the batch every reference names the old objects,
  which exist; after it the new ones, which were HEADed first; the old objects go only after.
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
  original; `clean: true`, nothing copied, when every key is already of one `media-clean/` stem and
  nothing is left to strip); the original picks the stem, a size sends it. Commit takes the original as
  `{key, bytes, etag}` and each size as `{index, key, bytes, sha256}`. Trash deletes up to 100 keys a
  call (`more` says call again). Discard and trash each make one R2 `delete_multiple`. Commit costs at
  most 23 subrequests of its own (3 reads, 9 HEADs before and 9 after the batch, the batch, the log
  entry), about 27 with the principal and the write counter; discard about 37 (3 reads, 30 HEADs, the
  delete); trash about 42 (2 reads, 36 HEADs, the delete, one D1 delete).

## Where a media path can be stored, and what commit does with it

Every store is matched by its text holding `/media/<id>/`, not by `post_media`: that table lists only
images a post shows, so a post that merely links the file (a Markdown link, an absolute
`https://<site>/media/<id>/<name>`, a raw `<a href>`) would keep a name that 404s. Each old file name
(original and every size) is replaced as the path `/media/<id>/<name>`, longest first, so an absolute
URL is rewritten too and another item's `/media/<other id>/` never is. The undo runs the same
statements with the pairs swapped, so it selects the same rows.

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
`settings` by key, webhooks by index). `commit_at_scale` (ignored test, in-memory SQLite on the build
machine, two revisions, one search row and one comment per post; six posts name the item, three only
by link): 25 / 81 / 133 ms at 1.7k / 8.5k / 15k posts with 0.5 KB bodies, 157 / 738 / 1,296 ms with
6 KB bodies. D1 bills rows read: one commit at 15k posts reads about 75,000 rows (15k posts, 30k
revisions, 15k search rows, about 15k comments, a few hundred more), the undo as much again. The Free
plan's 5 million rows a day then allows about 65 cleans a day; a site with 15k posts and 1,000 images
needs about 15 days of Free quota (at 1.7k posts about 8,500 rows a clean, 1,000 images in about two
days). Paid plans include 25 billion rows a month, so there it is time, not money.

## Limits, said plainly

- Copies already cached by browsers, CDNs, feed readers or web archives cannot be recalled; the old
  URLs answer 404 from the commit on (they were served `immutable` for a year).
- An editor's local unsaved copy may hold the old name; its save is refused as stale (version moved),
  but a copy pasted back by hand would point at a 404.
- Staged copies of an interrupted run stay in R2 until discarded; a stage whose answer was lost leaves a
  copy whose key the client never learned (only an R2 listing finds it).
- A loser's copies can be discarded only five minutes after they were staged (send them again then).
- `media_trash` rows hold old keys (real file names) until deleted, normally within the same request.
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
