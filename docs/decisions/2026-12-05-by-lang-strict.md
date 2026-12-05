# By_lang listings are strict (2026-12-05)

Owner's decision. While `multilang` = "by_lang" a reader picks a language and sees only posts
written in that language. This reverses, for by_lang only,
`2026-12-01-untranslated-posts-in-listings` (a group with no version in language X was listed in X
by its original, with a badge). The off mode is unchanged: it still shows every group once.

## Rule

In a page language X, by_lang lists only posts whose own `lang` is X: home and `/page/N`, tag,
series and author pages, the `/tag` and `/series` indexes (counts too), search, related posts,
prev/next, the 404 page's suggestions and the archive. A tag, series or author page, or an index,
with no such post is a 404. Feeds, the sitemap and `llms.txt` were already strict.

- The language switcher of a post lists only the languages the post has (its own and its
  translations): no link to another language's home in place of a missing translation. On other
  pages it stays: a language with no version of the page links its home (an empty home is a page,
  never a 404).
- The not-translated page is gone: `/<lang>/<slug>` of the default language's post is a 404 (a
  stored redirect still wins). No redirect from an original's slug to the translation either.
- The archive is per language: `/archive` (default language), `/<lang>/archive`,
  `/<lang>/archive/<year>` (with `/page/N`) for each listed non-default language; a footer link per
  page language, hreflang between the archive indexes and sitemap entries like the tag indexes, a
  404 when the language has no post. A post stored at `/<lang>/archive` is still served first.

## How

- `ReaderFilter::{NativeHome, NativeTag, NativeSeries, NativeAuthor, NativeYear}` and
  `PostStore::search_native`, `ReaderStore::reader_year_counts_native`; the pages pick them when
  `multilang` is not off. Memory store and D1 answer the same (contract case
  `reader_native_listings_hold_only_the_pages_language`).
- Migration 0025 adds partial covering indexes over the rows with `native = 1` (migration 0019's
  `native` column and `listing_counts.native` already hold the answer, so no row is rewritten and
  no trigger changes): `listing_home_native`, `listing_author_native`, `listing_series_native`,
  `tag_listing_native`, and `listing_counts_tag_native`, `listing_counts_series_native` for the
  `/tag` and `/series` counts (ordered by `native`). A page costs what it did: one counter row
  (`native`), one ordered index range, the page's own rows by primary key. Search drops its
  group probe (fewer reads). The old indexes stay for the off mode and for a Worker from before
  the migration.
- Cost (`tools/worker-test/listing-cost.test.mjs`, local D1, 2,000 posts, 3 languages): a
  save that changes no listing writes 0 more (draft autosave 17, re-save 14, title edit 18,
  create a draft 29: identical with and without the indexes); publishing a post with 5 tags and
  a series 102 -> 120 rows (+18), trash 69 -> 76 (+7), one tag swapped 38 -> 41 (+3), a tag
  merge on 2,000 posts 15,816 -> 17,418 (+1,602, bound 18,500 -> 20,200). The estimate of turning
  `multilang` on after edits (`frozen_diff.rs`) was raised to match (`W_ROW_CHANGED` 34 -> 44 and
  three more factors); it holds D1 within 7%. Migration 0025 itself: one pass over the listing
  tables, linear in posts (see the PR's drill table).

## Not done here

- In by_lang the non-native fallback rows of the non-default languages are never read any more.
  Stopping their maintenance would save writes; that is a follow-up (issue), with the flip cost.
- Language labels on list items and post pages come later.
