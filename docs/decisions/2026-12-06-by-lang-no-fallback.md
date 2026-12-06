# No fallback listing rows while by_lang

Issue #332. Since decision `2026-12-05-by-lang-strict` no by_lang page reads a listing row whose
post is in another language (`native = 0`), yet migration 0019's triggers still wrote one per group
and language. On a three-language site that was most of a publish's D1 rows.

Decision (owner/PM option "A"): migration 0028 changes the rule the triggers keep. For group G and
listed language X: G's published post in X; else, only while multilang is not "by_lang", G's
smallest published id; else no row. Off lists only `site_lang`, so fallbacks live only there.

- `listing_fallbacks (lang)` marks the languages whose fallbacks are built. The settings triggers,
  after their freeze/thaw work: while by_lang and something is marked, delete the marked
  languages' `native = 0` rows (the row triggers drop their tag rows and move the counters) and the
  marks; while off, build each unmarked listed language's missing rows as a diff and mark it. Both
  gates sit in the language list each statement is driven by, so a settings save with nothing to
  do reads no listing row or post.
- A language frozen while off keeps its rows and its mark: turning by_lang on purges its
  fallbacks with the rest. Thawed while off it is rebuilt from the dirty set (0022) and the build
  adds the groups the set never saw.
- Existing sites: by_lang ones lose every `native = 0` row once; off ones keep every row, and
  every built language (main and frozen, all built under the old rule) is marked.
- The CLI heal (`crates/cli/src/listing.rs`) wants the same rows and keeps the marks; the budget
  estimate of a frozen language listed again (`frozen_diff.rs`) takes the mode after the save.

Cost: turning by_lang off now writes the main language's fallback rows (one listing row and its
tag rows and counters per group with no post in the main language), and turning it on deletes
them.

## Budget (`api/v1/lang_budget.rs`, `d1/frozen_diff.rs`)

The guard of decision `2026-12-01-language-change-budget` estimates each part before the save and
refuses the whole save before any write (429 `settings.languages_over_d1` or
`settings.languages_over_budget` with `estimated_rows`, `limit_rows`, `left_rows`, `resets_at` and
`Retry-After`; `settings.languages_over_save` past one flip's cap). These codes already applied to
a `multilang` save, so no new code; the admin texts for turning off are the locale keys
`admin.settings.err_multilang_off_over_{d1,d1_never,budget,save}`.

- Adding a language (by_lang) builds its own posts' rows only: rows = its published posts
  (`COUNTERS` c12, one `posts_home` entry each), tags and series scaled from the main language
  per row; native rows cost their 0025 index entries: `5 x rows + 2 x in series + 3 x tag rows +
  1 + authors + 3 x (series + tag counters)`. A new main language while off gets every group,
  the missing ones as fallbacks at `3 + 1 x series + 2 x tags`.
- Turning off (or a new main language while off, unless marked) builds the main language's
  fallbacks (`Fallbacks::build_rows`): per row 5, per row in a series 2, per tag row 3, plus 2
  when its tag counter has native entries (it sits in `listing_counts_tag_native`), plus the mark;
  reads 2 per published post + 10 per row + 3 per row in a series + 5 per tag row. The count is
  one read (`FALLBACK_SQL`, shaped like the trigger step, linear in the published posts), run
  whenever the save builds fallbacks: no bound from the counters is safe, since published posts
  of a language no longer listed have no counter yet get a row each (PM review: a bound let such
  a flip pass at 12,668 estimated for 20,924 written). The same read counts the published posts
  of every language, so the walk of the build and of the slug guard (5 per post) covers those
  posts too. A tracked frozen language becoming the main one counts without its dirty groups
  (its thaw builds them).
- Turning on deletes the marked languages' fallbacks, from their counters (`entries - native`),
  no read: per row 3, per row in a series 1, per tag row 2 (+2 indexed), plus the mark; reads 1
  per row of the language (the walk) + 15 per row + 2 per row in a series + 12 per tag row. An
  untracked frozen language is left to its diff, which counts them gone.
- The thaw's diff factors (rows of a frozen language are native now) were refitted on 12 flips
  at 2,000 posts, each kind of edit alone (dates, tags swapped, posts trashed, new groups, drafts
  published, series moved): writes within 3.2%, reads within 11.6%. `W_ROW_CHANGED` 4.4 -> 8,
  `W_ROW_FLIPPED` 4.6 -> 2, `W_ROW_GONE` 3.5 -> 5, `W_TAG_CHANGED` 2.6 -> 2, a native tag row
  new 4 more (was 1) and gone 1.5 more (was 1).

| Save (fixture, test file) | Rows written: estimate / D1 | Rows read: estimate / D1 |
|---|---|---|
| Add fr, 2,000 posts (`lang-budget`) | 14,508 / 14,508 | 21,121 / 21,619 |
| Drop fr, 2,000 posts (`lang-budget`) | 3,950 / 3,950 | - |
| Off, 1,050 posts, 400 groups with no en (`multilang-fallback-budget`) | 6,177 / 6,177 | 15,878 / 15,039 |
| On after 50 edits, 400 fallbacks deleted, vi and fr thawed (same) | 4,857 / 4,852 | 18,579 / 18,723 |
| `site_lang` en -> vi while off, 140 vi fallbacks built (same) | 2,210 / 2,274 | 11,039 / 10,900 |
| On, en and vi fallbacks deleted (same) | 5,903 / 5,966 | 22,714 / 24,513 |
| Off, 1,000 more posts in unlisted de, each its own group (same) | 20,924 / 20,924 | 42,641 / 39,959 |
| On, their fallbacks deleted (same) | 15,301 / 15,301 | 56,323 / 60,601 |
| Off, 600 posts, 1 group with no en (`multilang-switch`) | 28 / 28 | 4,504 / 4,555 |
| On after 60 edits (same) | 318 / 325 | 2,415 / 2,506 |
| Off, 2,000 posts, 3 frozen, no fallback (`multilang-switch-langs`) | 10 / 10 | 14,292 / 14,355 |
| On after 200 edits, 3 frozen (same) | 1,974 / 2,014 | 10,663 / 10,518 |

Not covered: posts of an unlisted language are left out of the read term of adding a language
and of a thaw (counting them would read every post); several languages added at once are each
given every unbuilt post (an upper bound).
