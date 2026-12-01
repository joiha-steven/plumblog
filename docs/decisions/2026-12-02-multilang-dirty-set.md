# 2026-12-02 multilang: turning on rebuilds only what changed while off

Follows 2026-12-01-multilang-switch. There, off -> by_lang rebuilt each frozen language as a
diff, but every statement read the whole language whatever changed: at 15,000 posts with three
frozen languages about 1,060,000 D1 rows read after no edit at all, which the per-save read
cap refused, so a large site could not turn by_lang back on.

- While a language is frozen, migration 0022 records the translation groups whose listing
  could change in `listing_dirty` (a set: a group already there writes nothing). Sources, each
  a trigger with the WHEN of the listing trigger it shadows plus `EXISTS (SELECT 1 FROM
  listing_frozen)`:
  - a listed post inserted, deleted, or updated in a listing column (status, kind, lang,
    group, pinned, date, author, series, position; both groups when it changes group);
  - a link of a listed post to a tag added, removed or moved.
  Every other source reaches one of those: a tag deleted or merged
  (`crates/worker/src/d1/taxonomy.rs`) removes its links through the FK cascade (a merge also
  adds `into`'s links); a series deleted sets `series_id` NULL through its FK, an UPDATE of
  posts; a series merge or reorder and an author change are UPDATEs of posts; a post's delete
  removes its links first (0016). `site_lang`, `site_languages` and `multilang` are the
  settings triggers' own work: a frozen language becoming the main one is rebuilt from the
  set, and the old main one is frozen into the same run. Not covered, as before: REPLACE and
  SQL run with the triggers dropped (see the fallback below).
- Turning on, per frozen language listed again: delete the set's groups' rows with no listed
  post left, upsert their rows, then their tag rows, by primary key (group, language). A
  listing row depends only on its group's posts and a tag row on its listing row and that
  post's links, so the frozen rows of other groups are still right; the counters move through
  0019's row triggers (a frozen language keeps its home row), so nothing is recounted. The set
  is emptied once no language is frozen.
- Trust. Row `grp = 0` of the set holds its run (`since`, ms), written when a language freezes
  and no run is on; `listing_frozen_since` gives each language the run it froze in. A language
  is rebuilt from the set only when its run is the current one (`listing_frozen_tracked`);
  otherwise (frozen before 0022, or the set emptied by hand: its run row goes with it) it is
  rebuilt whole and recounted as in 0021 (`listing_thaw_full`). Hand edits of frozen rows that
  no trigger saw stay until `blog`'s heal, which runs on every deploy (it skips frozen
  languages and never touches the set).
- Cost of capture: by_lang sites pay nothing more (the gate finds `listing_frozen` empty). While
  off, at most one row written per write, after a primary key seek of the post.
- Budget (`lang_budget.rs`, `d1/frozen_diff.rs`). A tracked language's estimate reads its diff
  of the dirty groups only (`DIRTY_DIFF_SQL`, linear in them; not read when the set is empty).
  Writes use 0021's per-row factors plus the set's rows and run row, and each language's run
  row. Reads: 231 once, plus per language `128 + 10 x groups + 12.8 x listing rows new,
  changed or gone + 5.4 x tag rows new or changed + 17.1 x tag rows gone`, fitted on local D1
  (2,000 posts, three frozen languages, 0, 50 and 200 edits of each kind alone: within 2.1%).
  Untracked languages keep 0021's floor, bound and diff.
- A `multilang` flip may use at most 40% of the Free plan's day
  (`api::MULTILANG_FLIP_DAY_SHARE_PCT`): 2,000,000 reads (`MULTILANG_FLIP_MAX_READS`) and 40,000 writes (`MULTILANG_FLIP_MAX_ROWS`),
  for the whole save, not per language: turning on lists every frozen language again in one
  statement, and the rest of the day must stay for the site. A save that flips and also changes
  the list is held to the flip caps. A `site_lang`/`site_languages` change keeps its limits
  (`LANGUAGE_CHANGE_MAX_READS`, 1,000,000 reads; writes only by the day and the caller's cap),
  so adding a language still works up to about 18,000 posts in pairs (a first version of this
  decision put the 40% caps on every change, which stopped it at about 8,700). Either kind
  over its limits is refused with 429 `settings.languages_over_save` (renamed from
  `settings.languages_over_reads`, which covered reads only; `estimated_reads`, `limit_reads`,
  `estimated_rows`, `limit_rows`, the Free day for a list change); the message says to add the
  languages back one at a time. The day and per-token checks are unchanged.
