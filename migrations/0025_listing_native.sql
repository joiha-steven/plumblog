-- plumblog schema v25: strict by_lang listings. While `multilang` is "by_lang" a page in language
-- X lists only posts written in X (decision 2026-12-05-by-lang-strict), i.e. the rows of
-- migration 0019's tables with `native = 1`. Those rows are a subset the existing indexes cannot
-- skip to, so each page gets a partial covering index over them, ordered like the page. The
-- full indexes stay: `multilang` off still lists fallback rows (each group once).
-- Existing rows: nothing is rewritten; the counters already hold `native`.
-- Re-running: every CREATE has IF NOT EXISTS, so a second run writes 0 rows.
-- Cost: one entry per native row of the table it covers (see the PR for measured numbers).
-- Rollback: DROP INDEX the six names below (a Worker from before this never reads them).
CREATE INDEX IF NOT EXISTS listing_home_native
  ON listing (lang, pinned, published_at, post_id) WHERE native = 1;
CREATE INDEX IF NOT EXISTS listing_author_native
  ON listing (lang, author_id, published_at, post_id) WHERE native = 1;
CREATE INDEX IF NOT EXISTS listing_series_native
  ON listing (lang, series_id, series_position, published_at, post_id)
  WHERE native = 1 AND series_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS tag_listing_native
  ON tag_listing (lang, tag_id, published_at, post_id) WHERE native = 1;
-- `/tag` and `/series` of X list the taxa with a post written in X, most such posts first
-- (`native`, not `entries`: fallback rows no longer count). Same shape as 0019's two indexes,
-- ordered by `native`; those stay for a Worker from before this migration.
CREATE INDEX IF NOT EXISTS listing_counts_tag_native
  ON listing_counts (lang, native DESC, key_id) WHERE kind = 'tag' AND native > 0;
CREATE INDEX IF NOT EXISTS listing_counts_series_native
  ON listing_counts (lang, native DESC, key_id) WHERE kind = 'series' AND native > 0;
