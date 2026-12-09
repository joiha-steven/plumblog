# Language changes: a coarse guard replaces the exact row estimator

Context: core audit #616 found `api/v1/lang_budget.rs`, `d1/lang_budget.rs` and
`d1/frozen_diff.rs` (about 3,400 lines with their tests) estimated, to within 10%, the rows a
language change writes, then refused it when it did not fit the day. The point was only to keep
one change from burning D1 Free's 100,000 rows a day. Issue #618 asked for a simpler guard:
(a) refuse above N posts, or (b) run the change from the CLI in batches.

Measured on a copy (a worker over local D1, one translation group per post, 3 tags each, every
3rd post in a series; rows are D1's `rows_written` for the settings save, index entries billed):

| site posts | posts in fr | add fr | per post | drop fr | per post |
|---|---|---|---|---|---|
| 2,000 | 1,000 | 14,583 | 14.6 | 3,975 | 4.0 |
| 8,500 | 4,250 | 61,469 | 14.5 | 16,715 | 3.9 |
| 15,000 | 6,000 | 86,717 | 14.5 | 23,575 | 3.9 |
| 2,000 (6 tags) | 1,000 | 22,263 | 22.3 | 6,535 | 6.5 |

It is linear in the posts of the language being added or dropped (since migration 0028 a
`by_lang` build writes rows only for its own posts), and in tags per post.

Decision: (a). A guard, not an estimator: the bound is `posts x (8 + 3 x tags per post)` for an
add, `rows x (2 + tags per post)` for a drop, `site posts x (4 + 2 x tags per post)` for the
fallback rows a `multilang` flip builds or deletes, plus a frozen language's dirty groups
(`listing_dirty`) and 100 rows of slack. Tags per post come from the default language's counters.
It stays above every measurement (17 vs 14.6 at 3 tags, 26 vs 22.3 at 6; 5 vs 4.0 and 8 vs 6.5 for
drops: asserted in the unit tests and in `tools/worker-test/lang-guard*.test.mjs`). The refusal,
the day-left check, the caller's budget and the reservation settled by `settle_writes` are the
ones that were there; only the number they are given is simpler.

Effect on a Free site, empty day, 3 tags per post: adding a language works up to about 5,800
posts in it (3,800 at 6 tags), dropping one up to about 19,000, flipping `multilang` up to about
9,500 posts in all. Above that the save is refused with `settings.languages_over_d1` and no
`resets_at`: the admin says to move the site to Workers Paid first (locale keys
`err_languages_over_d1_never`, `err_multilang_off_over_d1_never`). At 15,000 posts a change that
would really bill 87,000 rows is refused, because its bound is 255,000; that is the price of not
counting exactly. A site that size is expected to be on Workers Paid.

Why not (b): batching needs a resumable state machine (a half-built language is visible to the
reader) and a new CLI path, more code than the estimator it replaces, for a case that Workers
Paid already solves. Revisit if real Free sites above these sizes show up.

Removed with it:
- The per-save read and write caps (`LANGUAGE_CHANGE_MAX_READS`, `MULTILANG_FLIP_MAX_READS`,
  `MULTILANG_FLIP_MAX_ROWS`) and the error `settings.languages_over_save` with its locale keys in
  every language and its admin text: reads are 50x cheaper than writes on the Free day and the
  post-count bound already keeps a change small enough to read in one statement.
- The exact fallback count (`FALLBACK_SQL`), the frozen-language diffs (`DIFF_SQL`,
  `DIRTY_DIFF_SQL`) and their SQL-plan tests, the estimate columns of the ignored scale test
  (`crates/cli/tests/listing/scale.rs` still times the migrations and flips), and the Worker tests
  `multilang-fallback-budget` and `multilang-switch-langs`, which only held those estimates to D1.
  What the flips do (fallbacks built and deleted, the diff equal to a fresh build, a lost dirty
  set rebuilt whole) stays asserted in `multilang-switch.test.mjs` and the SQL rule tests.
- The slug checks for turning `multilang` off stay (`lang_guard.rs`).

Supersedes the estimator parts of 2026-12-01-language-change-budget, 2026-12-01-multilang-switch,
2026-12-02-multilang-dirty-set and 2026-12-06-by-lang-no-fallback; their triggers and migrations
are unchanged.
