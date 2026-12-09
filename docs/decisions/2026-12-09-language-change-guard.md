# Language changes: a coarse guard replaces the exact row estimator

Context: core audit #616 found `api/v1/lang_budget.rs`, `d1/lang_budget.rs` and
`d1/frozen_diff.rs` (about 3,400 lines with their tests) estimated, to within 10%, the rows a
language change writes, then refused it when it did not fit the day. The point was only to keep
one change from burning D1 Free's 100,000 rows a day. Issue #618 asked for a simpler guard:
(a) refuse above N posts, or (b) run the change from the CLI in batches.

Measured on 2026-12-09 with the fixture of `tools/worker-test/lang-guard-sizes.test.mjs` on the old
build, CI run 48282038039 (wrangler dev, local D1; the test prints bound and billed for each size, e.g. 72,504 against
61,469 at 8,500 posts = 1.18x, 17,179 against 14,508 at 2,000 = 1.18x; one translation group per post, 3 tags each, every 3rd post in a series; rows are the `rows_written`
the Worker logs for the settings save, which counts index entries):

| site posts | posts in fr | add fr | per post | drop fr | per post |
|---|---|---|---|---|---|
| 2,000 | 1,000 | 14,583 | 14.6 | 3,975 | 4.0 |
| 8,500 | 4,250 | 61,469 | 14.5 | 16,715 | 3.9 |
| 15,000 | 6,000 | 86,717 | 14.5 | 23,575 | 3.9 |
| 2,000 (6 tags) | 1,000 | 22,263 | 22.3 | 6,535 | 6.5 |

It is linear in the posts of the language being added or dropped (since migration 0028 a
`by_lang` build writes rows only for its own posts), and in tags per post.

Decision: (a). A guard, not an estimator: the bound is `posts x (8 + 3 x tags per post)` for an
add, `rows x (2 + tags per post)` for a drop, `posts outside the main language x (5 + 6 x tags per post)` for the
fallback rows (measured 60,707 rows for 2,900 groups at 3 tags: 20.9 each) a `multilang` flip builds or deletes, plus a frozen language's dirty groups
(`listing_dirty`) and 100 rows of slack. Tags per post come from the default language's counters.
The fallback count is the posts outside the main language, in every language, listed or not
(one indexed count): a site that dropped a language still has its posts, and turning multilang
off or on gives or takes a row for each of their groups. A flip with an unchanged language list
is checked too. The added language's tags per post come from its own tag links (one indexed
count), the higher of that and the default language's. The bound sits 1.17x above the 3-tag
measurement (17 vs 14.6 per post; 26 vs 22.3 at 6 tags; 5 vs 4.0 and 8 vs 6.5 for drops: asserted
in the unit tests and in `tools/worker-test/lang-guard*.test.mjs`). The change is compared with 90%
of the plan's day (`DAY_ALLOWANCE_PCT`), not the whole of it, so the site's own writes keep a tenth. The refusal,
the day-left check, the caller's budget and the reservation settled by `settle_writes` are the
ones that were there; only the number they are given is simpler.

Effect on a Free site, empty day, 3 tags per post: adding a language works up to about 5,200
posts in it (3,400 at 6 tags), dropping one up to about 17,000, flipping `multilang` up to about
3,900 posts outside the main language (a single-language site flips freely). Above that the save is refused with `settings.languages_over_d1` and no
`resets_at`: the admin says to move the site to Workers Paid first (locale keys
`err_languages_over_d1_never`, `err_multilang_off_over_d1_never`). At 15,000 posts a change that
would really bill 87,000 rows is refused, because its bound is above 100,000; that is the price of not
counting exactly. A site that size is expected to be on Workers Paid.

Why not (b): batching needs a resumable state machine (a half-built language is visible to the
reader) and a new CLI path, more code than the estimator it replaces, for a case that Workers
Paid already solves. Revisit if real Free sites above these sizes show up.

Removed with it:
- The per-save read and write caps (`LANGUAGE_CHANGE_MAX_READS`, `MULTILANG_FLIP_MAX_READS`,
  `MULTILANG_FLIP_MAX_ROWS`) and the admin's text for `settings.languages_over_save` in every
  language: reads are 50x cheaper than writes on the Free day and the
  post-count bound already keeps a change small enough to read in one statement.
- The exact fallback count (`FALLBACK_SQL`), the frozen-language diffs (`DIFF_SQL`,
  `DIRTY_DIFF_SQL`) and their SQL-plan tests, the estimate columns of the ignored scale test
  (`crates/cli/tests/listing/scale.rs` still times the migrations and flips), and the Worker tests
  `multilang-fallback-budget` and `multilang-switch-langs`, which held those estimates to D1.
  What the flips do (fallbacks built and deleted, the diff equal to a fresh build, a lost dirty
  set rebuilt whole) stays asserted in `multilang-switch.test.mjs` and the SQL rule tests; the
  case `multilang-fallback-budget` had of posts in a language no longer listed is now
  `posts_in_unlisted_languages_are_counted_by_a_flip` and a Worker test in
  `lang-guard-sizes.test.mjs`.
- The error code `settings.languages_over_save` stays as a retired code (never sent), with its
  system-log label, because sites that ran v0.1.0 or v0.1.1 have `api.limit_refused` rows with it;
  the log reader also shows a code it does not know raw instead of failing the page.
- The slug checks for turning `multilang` off stay (`lang_guard.rs`).

Supersedes the estimator parts of 2026-12-01-language-change-budget, 2026-12-01-multilang-switch,
2026-12-02-multilang-dirty-set and 2026-12-06-by-lang-no-fallback; their triggers and migrations
are unchanged.

Reads. The guard now reads one index entry per published post (the site count and each asked
language's own count) and the tag links of the language being added: about 4 per post, so a
refusal at 15,000 posts reads about 60,000 rows (1.2% of the Free day's 5,000,000), a 2,000-post
site about 4,000-8,000. The read thresholds in the Worker tests rose for that (300 to 6,000,
1,300 to 12,000, 8,000 to 60,000, 1,000 to 3,000); the old guard read counters only because it
estimated from them, and reads cost 50x less than writes. A change of `site_lang` while off counts
the posts outside the new main language, as the new language gets a fallback row for each group.
