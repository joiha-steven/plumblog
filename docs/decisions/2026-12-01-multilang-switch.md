# 2026-12-01 multilang: off or by_lang

Setting `multilang` (`api::MULTILANG_SETTING`), the JSON string `"off"` or `"by_lang"`; the API
refuses anything else (400 `settings.multilang_invalid`).

- **by_lang**: what sites did before: `site_lang` plus the valid items of `site_languages`, each
  language with its own home, tag, series and author lists (each translation group once).
- **off** (and no row): the whole site is in `site_lang`. Effective languages are `[site_lang]`
  (`parse_settings`, and migration 0021's `listing_langs` view, which reads `site_languages`
  only while `multilang` is `"by_lang"`). The main language's listing rows already list every
  group once, by its main-language version, else by the group's original. `site_languages`
  stays stored, so turning by_lang back on restores every language.
- Frozen, not dropped (changed the same day: dropping and rebuilding a large multilingual site
  passed the Free plan's 100,000 writes a day). by_lang -> off writes only a mark per language
  (`listing_frozen`, migration 0021); their rows stay, no trigger maintains them (the triggers
  that could are recreated to act on listed languages only) and nothing reads them: pages use
  the listed languages only, and `blog`'s heal skips frozen languages. Off -> by_lang (or a
  frozen language becoming the main one) makes each frozen language right as a diff, like
  0019's backfill: rows of groups gone are deleted, listing and tag rows upserted where they
  differ, counters recounted where they differ. A site off for a while pays for what changed.
  A language that is not in `site_languages` when by_lang comes back is dropped, as a removed
  language always was; while by_lang, removing a language still drops it. While off, editing
  `site_languages` writes no listing row and takes effect at the next flip on.
- Budget (`lang_budget.rs`, `d1/frozen_diff.rs`). by_lang -> off: the save (2 rows) plus one
  `listing_frozen` mark per language; reads 141 plus 15 per frozen language, whatever the
  site's size (the settings triggers' drops test the mode inside their language list, so off
  finds no language and visits no row: 2,443 -> 171 rows read at 600 posts, about 7,600 -> 186
  at 2,000).
  Off -> by_lang: per frozen language one counting read (`DIFF_SQL`, modelled on the heal's
  `read_sql`) of what its rebuild changes: listing rows new, changed (of them, changing
  nativeness), gone; tag rows new (of them native), changed (of them changing nativeness),
  gone (of them native). Writes, in D1 rows: `5.5 new + 3.4 changed + 3.7 flipped + 3.5 gone`
  per listing row, `3 new + 2 changed + 1 flipped + 2 gone + 1 per native new or gone` per tag
  row (native rows also move the partial counter indexes), rounded up, plus 1 for the mark,
  plus the save. Reads: `3 x published posts + 4.3 x (stored + resulting listing rows) + 2.9 x
  (stored + resulting tag rows) + 4 per listing row and 6 per tag row changed`: every statement
  of the rebuild reads the whole language whatever changed, so only writes shrink with the
  diff. Factors fitted on D1's `rows_written`/`rows_read` over 36 flips (600 to 2,000 posts,
  1 to 3 tags per post, each kind of edit alone): writes within 7%, reads within 3%;
  `multilang-switch.test.mjs` holds them to 10% and 15% (as `lang-budget.test.mjs`).
  The counting read costs about what the rebuild reads, so it runs only when needed: first the
  rebuild's floor (its reads with nothing changed, from the counters) must be under
  the flip's read limit (`api::MULTILANG_FLIP_MAX_READS` since 2026-12-02) (else refused before any diff read); then each frozen
  language's bound is tried (`bound_rows`: every wanted key new and every stored key gone at
  the native factors, wanted sizes from the main language; a changed row costs less than both);
  when the bound fits the day and the read limit it is reserved and settled to the real rows
  after the request, and the diff is not read. Three frozen languages at 2,000 posts: 94,608
  estimated vs 93,587 read by D1 after no edit, 100,509 vs 102,593 after 200 edits (the
  per-language post term holds). At 15,000 posts with three frozen languages (the scale
  fixture) the floor is about 1,057,000, so turning on is refused by the read cap. Changed
  2026-12-02 (`2026-12-02-multilang-dirty-set.md`): turning on rebuilds only the groups changed
  while off, and the read cap became a per-save share of the Free day.
- Defaults: migration 0021 stores `"by_lang"` for an existing site that uses more than one
  language (published posts or pages in two languages, or `site_languages` with a valid language
  besides the main one), `"off"` for any other existing site, and nothing for a new, empty
  database (no row is off). So no existing site changes what it lists.
- by_lang -> off is refused (409 `settings.multilang_slug_clash`, `clashes`: pairs of post ids,
  at most 50) while two posts listed in the main language, or such a post and a published page
  chosen by the same rule, share a slug: off serves them all at `/<slug>`, so one would be
  unreachable. One read, linear in the groups and pages.
- 2026-12-02 A `site_lang` change while off is refused the same way, for the new main language:
  it changes which post of each group off serves (group G with en `a` and fr `x`, group H with
  only en `x`: fine in en, two posts at `/x` in fr). That language's `listing` rows are frozen
  or missing, so the pairs are chosen from `posts` by the triggers' rule (one read, about 2
  rows per published post). `tools/worker-test/multilang-main-lang.test.mjs`.
- No third "one site, every language mixed" mode: with listings showing each group once it would
  list exactly what off lists, so it would only be a second name for off.

Not yet (later work): reader routing and redirects while off, badges, feeds and sitemap, and the
post rules (a new post's language and slug while off).
