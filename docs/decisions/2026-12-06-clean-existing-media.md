# Cleaning existing media (anonymity mode, part A: the Worker routes)

Decided 2026-12-06 for anonymity mode (2026-12-05-anonymity-mode.md): an item uploaded while the mode
was off keeps its metadata and the file name it had on the owner's device, in R2 and in every URL that
names it. This adds the Worker side of cleaning one item; the CLI and the admin screen are later
parts.

## Shape

Four owner routes (`settings.manage`), each 409 `media.anonymity_off` unless the mode is on:
`POST /api/v1/media/{id}/clean/stage`, `.../clean/commit`, `POST /api/v1/media/clean/discard` and
`.../clean/trash` (crates/worker/src/api/v1/media_clean.rs, crates/worker/src/d1/media_clean.rs).

- Stage copies one part per call (the original, or one size), stripped with `Mode::All`, to a new key
  with R2's SHA-256 check. One part per call because the Free plan gives a request 10 ms CPU and 50
  subrequests: a 20 MiB original plus eight sizes in one request would pass both. A staged copy is
  stored bytes, so it reserves its size against the daily upload cap like an upload (refused with
  429 `media.daily_quota` before anything is written; given back if the put fails).
- Cleaned copies live under their own prefix, `media-clean/<22 base64url>/<16 hex>.<ext>` (sizes
  `...-<width>-<sha256>.<ext>`), which is also their final place: R2 cannot rename, so commit points the
  row at them instead of copying them back under `media/`. The prefix tells a staged copy from a live
  original by its key alone, so discard can refuse every `media/` key without a lookup. Each part has its
  own random folder (a size is staged without knowing where its original went); the stem ties them.
- Commit checks the body against the row (stem, type, width and hash in each key, one entry per size in
  order), that no item uses the keys, and HEADs each copy (size and R2's stored SHA-256 must match; no
  re-hash). Then one D1 batch: the row update first, guarded by the old key and the old `variants_json`,
  which also writes a random per-commit value into `media.clean_run`; every other statement runs only
  while the row holds that value. So a commit that lost a race, even to one with the same body (the
  row's new state would then match, which is why the guard is not "the row holds the new key"), or
  whose item got a new size since staging, changes nothing (409 `media.clean_conflict`). The old keys go
  into `media_trash` (migration 0029, with the item's id) in that batch.
- After the batch the commit HEADs the new copies again. A discard may have deleted them between the
  first HEADs and the batch (no row named them yet): then an undo batch, guarded by the same run, puts
  every name back, removes the run's trash rows and last moves the row back to its old keys, which
  still exist; nothing is deleted and the answer is 409 `media.clean_conflict`. Only after this are the
  old objects deleted and their rows forgotten. `old_keys_left` names any delete that failed; the trash
  route retries them.
- The same commit sent again (its answer was lost after the batch) finds the row already on exactly
  its keys: it answers 200 and deletes that item's keys in `media_trash` (only those).
- A size added while a clean commits: `POST /api/v1/media/{id}/variants` now swaps `variants_json`
  only while the row still has the `r2_key` it read (`replace_media_variants_at`); otherwise it deletes
  its object and answers 409 `media.clean_conflict` (add it again). Before, its retry appended an entry
  named after the old original into the cleaned row, bringing the real name back.
- The order keeps every post showing an image: before the batch every reference names the old objects,
  which exist; after it the new ones, which were HEADed first; the old objects go only after.
- Discard deletes only `media-clean/` keys no row names and whose R2 upload time is at least five
  minutes old (`young` lists the others; at most 30 keys a call, one HEAD each). The re-HEAD above is
  what makes a race safe; the age only keeps a run's copies while that run is plausibly still going (a
  commit takes seconds). Trash deletes only keys listed in `media_trash` that no row has as its
  original. Neither can reach a live original.
- Answers and budgets: stage answers `{clean, key, bytes, sha256, stem}` (`clean: true`, nothing
  copied, when every key is already of one `media-clean/` stem and nothing is left to strip); the
  original picks the stem, a size sends it. Trash deletes up to 100 keys a call (`more` says call
  again). Discard and trash each make one R2 `delete_multiple`. Commit costs at most 33 subrequests of its own
  (3 reads, 9 HEADs before and 9 after the batch, the batch, the log entry, 9 deletes, one D1
  delete), about 37 with the principal and the write counter; discard about 36.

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
- Staging hashes the cleaned part in the Worker (R2 needs the hash and the client cannot know the
  stripped bytes). `scripts/perf` (`clean_stage_perf_largest_original`) measured a 20 MiB JPEG on the
  build machine: strip 2.8 ms natively, SHA-256 82 ms in pure Rust (an upper bound; the Worker uses
  WebCrypto, native code, roughly 4-8 times faster). Wasm runs the strip about 2-3 times slower and the
  body is copied in and out of wasm memory, so a stage of an original above a few MiB likely passes the
  Free plan's 10 ms CPU; to be measured on the demo before the admin flow ships.
