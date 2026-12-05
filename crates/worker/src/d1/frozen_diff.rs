//! What making a frozen language right again will write and read (migration 0021: `off` ->
//! `by_lang` rebuilds each frozen language as a diff). Pure: one read's SQL and the cost formula,
//! so the CLI's plan and scale tests use the same text (`#[path]` from crates/cli/tests/listing).

/// Rows a settings save writes besides the listing: the settings row and the version bump.
pub const SAVE_ROWS: i64 = 2;

/// One frozen language ?1: its rows as the rebuild would make them (`w`, `wt`: per group with a
/// listed post the group's post in ?1, else, unless ?2 (1: multilang is `"by_lang"` after the
/// save, migration 0028), its smallest id, and that post's tags) against its stored rows,
/// counted by kind of change; with ?2 a stored row of a group with no listed post in ?1 goes. The published posts once (`posts_by_date`), each
/// group by two seeks of `posts_group_lang`, then each wanted row by one primary key seek of
/// the stored one, and each stored row by one seek of what it should be (the group's posts, a
/// wanted tag row): linear in the posts and the language's rows, like the CLI heal's batch
/// read (crates/cli/src/listing.rs `read_sql`) and about what the rebuild itself reads.
pub const DIFF_SQL: &str = "\
    WITH w AS MATERIALIZED (SELECT p.translation_group AS grp, p.id AS post_id, p.pinned, \
      p.published_at, p.author_id, p.series_id, p.series_position, p.lang = ?1 AS native \
      FROM (SELECT DISTINCT translation_group AS g FROM posts INDEXED BY posts_by_date \
        WHERE status = 'published' AND kind = 'post') gs CROSS JOIN posts p \
      WHERE p.id = COALESCE( \
        (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g \
          AND o.lang = ?1 AND o.status = 'published' AND o.kind = 'post'), \
        (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang \
          WHERE o.translation_group = gs.g AND o.status = 'published' AND o.kind = 'post' \
          AND NOT ?2))), \
    wt AS MATERIALIZED (SELECT w.grp, pt.tag_id, w.published_at, w.post_id, w.native \
      FROM w CROSS JOIN post_tags pt ON pt.post_id = w.post_id), \
    r AS (SELECT SUM(s.grp IS NULL) AS new, \
      SUM(s.grp IS NOT NULL AND (s.post_id IS NOT w.post_id OR s.pinned IS NOT w.pinned \
        OR s.published_at IS NOT w.published_at OR s.author_id IS NOT w.author_id \
        OR s.series_id IS NOT w.series_id OR s.series_position IS NOT w.series_position \
        OR s.native IS NOT w.native)) AS changed, \
      SUM(s.native IS NOT w.native AND s.grp IS NOT NULL) AS flipped \
      FROM w LEFT JOIN listing s ON s.grp = w.grp AND s.lang = ?1), \
    t AS (SELECT SUM(s.grp IS NULL) AS new, SUM(s.grp IS NULL AND wt.native) AS new_native, \
      SUM(s.grp IS NOT NULL AND (s.published_at IS NOT wt.published_at \
        OR s.post_id IS NOT wt.post_id OR s.native IS NOT wt.native)) AS changed, \
      SUM(s.native IS NOT wt.native AND s.grp IS NOT NULL) AS flipped \
      FROM wt LEFT JOIN tag_listing s ON s.grp = wt.grp AND s.lang = ?1 \
        AND s.tag_id = wt.tag_id), \
    g AS (SELECT SUM(NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang \
        WHERE o.translation_group = s.grp AND o.status = 'published' AND o.kind = 'post' \
        AND (o.lang = ?1 OR NOT ?2))) AS gone \
      FROM listing s INDEXED BY listing_home WHERE s.lang = ?1), \
    gt AS (SELECT SUM(x.gone) AS gone, SUM(x.gone AND x.native) AS gone_native \
      FROM (SELECT NOT EXISTS (SELECT 1 FROM wt WHERE wt.grp = s.grp \
        AND wt.tag_id = s.tag_id) AS gone, s.native AS native \
        FROM tag_listing s INDEXED BY tag_listing_page WHERE s.lang = ?1) x) \
    SELECT COALESCE(r.new, 0) AS c0, COALESCE(r.changed, 0) AS c1, \
      COALESCE(r.flipped, 0) AS c2, COALESCE(g.gone, 0) AS c3, COALESCE(t.new, 0) AS c4, \
      COALESCE(t.new_native, 0) AS c5, COALESCE(t.changed, 0) AS c6, \
      COALESCE(t.flipped, 0) AS c7, COALESCE(gt.gone, 0) AS c8, \
      COALESCE(gt.gone_native, 0) AS c9 FROM r, t, g, gt";

/// [`DIFF_SQL`] for a frozen language whose changes are all in `listing_dirty` (migration
/// 0022, `listing_frozen_tracked`): only the set's groups can differ, so only they are read.
/// Per group of the set one seek of `posts_group_lang` (two for the representative), one
/// primary key seek of its stored row and a range of its stored tag rows (group, language):
/// linear in the groups changed while off, never in the site.
pub const DIRTY_DIFF_SQL: &str = "\
    WITH d AS MATERIALIZED (SELECT grp AS g FROM listing_dirty WHERE grp > 0), \
    w AS MATERIALIZED (SELECT p.translation_group AS grp, p.id AS post_id, p.pinned, \
      p.published_at, p.author_id, p.series_id, p.series_position, p.lang = ?1 AS native \
      FROM d gs CROSS JOIN posts p \
      WHERE p.id = COALESCE( \
        (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g \
          AND o.lang = ?1 AND o.status = 'published' AND o.kind = 'post'), \
        (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang \
          WHERE o.translation_group = gs.g AND o.status = 'published' AND o.kind = 'post' \
          AND NOT ?2))), \
    wt AS MATERIALIZED (SELECT w.grp, pt.tag_id, w.published_at, w.post_id, w.native \
      FROM w CROSS JOIN post_tags pt ON pt.post_id = w.post_id), \
    r AS (SELECT SUM(s.grp IS NULL) AS new, \
      SUM(s.grp IS NOT NULL AND (s.post_id IS NOT w.post_id OR s.pinned IS NOT w.pinned \
        OR s.published_at IS NOT w.published_at OR s.author_id IS NOT w.author_id \
        OR s.series_id IS NOT w.series_id OR s.series_position IS NOT w.series_position \
        OR s.native IS NOT w.native)) AS changed, \
      SUM(s.native IS NOT w.native AND s.grp IS NOT NULL) AS flipped \
      FROM w LEFT JOIN listing s ON s.grp = w.grp AND s.lang = ?1), \
    t AS (SELECT SUM(s.grp IS NULL) AS new, SUM(s.grp IS NULL AND wt.native) AS new_native, \
      SUM(s.grp IS NOT NULL AND (s.published_at IS NOT wt.published_at \
        OR s.post_id IS NOT wt.post_id OR s.native IS NOT wt.native)) AS changed, \
      SUM(s.native IS NOT wt.native AND s.grp IS NOT NULL) AS flipped \
      FROM wt LEFT JOIN tag_listing s ON s.grp = wt.grp AND s.lang = ?1 \
        AND s.tag_id = wt.tag_id), \
    g AS (SELECT SUM(NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang \
        WHERE o.translation_group = s.grp AND o.status = 'published' AND o.kind = 'post' \
        AND (o.lang = ?1 OR NOT ?2))) AS gone \
      FROM d CROSS JOIN listing s ON s.grp = d.g AND s.lang = ?1), \
    gt AS (SELECT SUM(x.gone) AS gone, SUM(x.gone AND x.native) AS gone_native \
      FROM (SELECT NOT EXISTS (SELECT 1 FROM wt WHERE wt.grp = s.grp \
        AND wt.tag_id = s.tag_id) AS gone, s.native AS native \
        FROM d CROSS JOIN tag_listing s ON s.grp = d.g AND s.lang = ?1) x) \
    SELECT COALESCE(r.new, 0) AS c0, COALESCE(r.changed, 0) AS c1, \
      COALESCE(r.flipped, 0) AS c2, COALESCE(g.gone, 0) AS c3, COALESCE(t.new, 0) AS c4, \
      COALESCE(t.new_native, 0) AS c5, COALESCE(t.changed, 0) AS c6, \
      COALESCE(t.flipped, 0) AS c7, COALESCE(gt.gone, 0) AS c8, \
      COALESCE(gt.gone_native, 0) AS c9 FROM r, t, g, gt";

/// [`DIFF_SQL`]'s answer for one language. "Native": the row's post is written in the language
/// (only native rows count in the partial counter indexes, so they cost a write more).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrozenDiff {
    /// `listing` rows to insert (a group with no stored row), to update (stored, but another
    /// post, date, author, series or nativeness; `rows_flipped` of them change nativeness),
    /// and to delete (no listed post left).
    pub rows_new: i64,
    pub rows_changed: i64,
    pub rows_flipped: i64,
    pub rows_gone: i64,
    /// `tag_listing` rows the same way, by (group, tag).
    pub tags_new: i64,
    pub tags_new_native: i64,
    pub tags_changed: i64,
    pub tags_flipped: i64,
    pub tags_gone: i64,
    pub tags_gone_native: i64,
}

impl FrozenDiff {
    /// From [`DIFF_SQL`]'s columns `c0`..`c9`, in order.
    #[must_use]
    pub fn from_columns(c: [i64; 10]) -> Self {
        Self {
            rows_new: c[0],
            rows_changed: c[1],
            rows_flipped: c[2],
            rows_gone: c[3],
            tags_new: c[4],
            tags_new_native: c[5],
            tags_changed: c[6],
            tags_flipped: c[7],
            tags_gone: c[8],
            tags_gone_native: c[9],
        }
    }

    /// The counts in [`Self::from_columns`]'s order.
    #[must_use]
    pub fn columns(&self) -> [i64; 10] {
        [
            self.rows_new,
            self.rows_changed,
            self.rows_flipped,
            self.rows_gone,
            self.tags_new,
            self.tags_new_native,
            self.tags_changed,
            self.tags_flipped,
            self.tags_gone,
            self.tags_gone_native,
        ]
    }

    /// D1 rows the rebuild writes for this language, its `listing_frozen` mark's delete
    /// included: per changed row a measured factor (in tenths: the row, its index entries and
    /// the counter rows its triggers move), rounded up.
    #[must_use]
    pub fn rows(&self) -> i64 {
        let tenths = W_ROW_NEW * self.rows_new
            + W_ROW_CHANGED * self.rows_changed
            + W_ROW_FLIPPED * self.rows_flipped
            + W_ROW_GONE * self.rows_gone
            + W_TAG_NEW * self.tags_new
            + W_TAG_NEW_NATIVE * self.tags_new_native
            + W_TAG_GONE_NATIVE * self.tags_gone_native
            + W_TAG_CHANGED * self.tags_changed
            + W_TAG_FLIPPED * self.tags_flipped
            + W_TAG_GONE * self.tags_gone;
        (tenths + 9) / 10 + 1
    }

    /// D1 rows the rebuild reads for this language. 0021's statements run over the whole
    /// language whatever changed: the published posts once and each group (`site_posts`,
    /// `LangCounters::site_posts`), its listing rows (`stored_rows`, kept by its counters, and
    /// the rows it will hold), its tag rows likewise; then each changed row's triggers.
    #[must_use]
    pub fn reads(&self, site_posts: i64, stored_rows: i64, stored_tags: i64) -> i64 {
        let rows = stored_rows + self.rows_new - self.rows_gone;
        let tags = stored_tags + self.tags_new - self.tags_gone;
        let tenths = R_POST * site_posts
            + R_ROW * (stored_rows + rows)
            + R_TAG * (stored_tags + tags)
            + R_ROW_CHANGED * (self.rows_new + self.rows_changed + self.rows_gone)
            + R_TAG_CHANGED * (self.tags_new + self.tags_changed + self.tags_gone);
        (tenths + 9) / 10
    }

    /// D1 rows the rebuild from the dirty set reads for this language (migration 0022): a
    /// fixed part (the language's share of the list and the set's run), per group of the set
    /// (`groups`: its representative's seeks and its stored rows, in each of the four
    /// statements), then per changed row its triggers: a listing row new, changed or gone, a
    /// tag row new or changed, a tag row gone (its counter's update reads the most).
    #[must_use]
    pub fn dirty_reads(&self, groups: i64) -> i64 {
        let tenths = R_DIRTY
            + R_DIRTY_GROUP * groups
            + R_DIRTY_ROW * (self.rows_new + self.rows_changed + self.rows_gone)
            + R_DIRTY_TAG * (self.tags_new + self.tags_changed)
            + R_DIRTY_TAG_GONE * self.tags_gone;
        (tenths + 9) / 10
    }

    /// The most [`Self::rows`] can be, before the diff is read, for a language holding
    /// `stored` (listing rows, tag rows) and about to hold `wanted`. Each wanted key is new or
    /// changed, each stored key changed or gone, and a change costs less than a new row plus a
    /// gone one, so the worst is every wanted key new and every stored key gone, each at its
    /// costliest (native) factor.
    #[must_use]
    pub fn bound_rows(stored: (i64, i64), wanted: (i64, i64)) -> i64 {
        let tenths = W_ROW_NEW * wanted.0
            + W_ROW_GONE * stored.0
            + (W_TAG_NEW + W_TAG_NEW_NATIVE) * wanted.1
            + (W_TAG_GONE + W_TAG_GONE_NATIVE) * stored.1;
        (tenths + 9) / 10 + 1
    }

    /// The most [`Self::reads`] can be, the same way.
    #[must_use]
    pub fn bound_reads(site_posts: i64, stored: (i64, i64), wanted: (i64, i64)) -> i64 {
        let tenths = R_POST * site_posts
            + (R_ROW + R_ROW_CHANGED) * (stored.0 + wanted.0)
            + (R_TAG + R_TAG_CHANGED) * (stored.1 + wanted.1);
        (tenths + 9) / 10
    }
}

/// The fallback rows (`native = 0`) migration 0028's settings triggers build in language ?1
/// while multilang is off (its step after the thaw: per group with a published post and no row
/// in ?1, a row for the group's post in ?1, else its smallest id): the groups, those in a
/// series, and the tag rows of their posts. With ?2 the groups of `listing_dirty` are left out
/// (a tracked frozen language: its thaw rebuilds them, fallbacks included). c3: the tag rows
/// whose counter in ?1 has native entries (it sits in `listing_counts_tag_native`, so moving it
/// writes that index entry too: two rows more). c4: the published posts of every language, listed
/// or not (the walk the build and the slug guard make; the counters know only listed ones). The published
/// posts once (`posts_by_date`), each group by one primary key seek of its row and, when it
/// has none, two seeks of `posts_group_lang`; then each missing group's post and its tag links.
pub const FALLBACK_SQL: &str = "\
    WITH m AS MATERIALIZED (SELECT COALESCE( \
        (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g \
          AND o.lang = ?1 AND o.status = 'published' AND o.kind = 'post'), \
        (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang \
          WHERE o.translation_group = gs.g AND o.status = 'published' AND o.kind = 'post')) AS id \
      FROM (SELECT DISTINCT translation_group AS g FROM posts INDEXED BY posts_by_date \
        WHERE status = 'published' AND kind = 'post') gs \
      WHERE NOT EXISTS (SELECT 1 FROM listing x WHERE x.grp = gs.g AND x.lang = ?1) \
        AND NOT (?2 AND EXISTS (SELECT 1 FROM listing_dirty d WHERE d.grp = gs.g))) \
    SELECT COUNT(*) AS c0, COALESCE(SUM(p.series_id IS NOT NULL), 0) AS c1, \
      (SELECT COUNT(*) FROM m CROSS JOIN post_tags pt ON pt.post_id = m.id) AS c2, \
      (SELECT COUNT(*) FROM m CROSS JOIN post_tags pt ON pt.post_id = m.id \
        WHERE EXISTS (SELECT 1 FROM listing_counts c WHERE c.kind = 'tag' AND c.lang = ?1 \
          AND c.key_id = pt.tag_id AND c.native > 0)) AS c3, \
      (SELECT COUNT(*) FROM posts INDEXED BY posts_by_date \
        WHERE status = 'published' AND kind = 'post') AS c4 \
    FROM m CROSS JOIN posts p ON p.id = m.id";

/// Fallback rows of one language (migration 0028): built by turning multilang off (or a new
/// main language while off, [`FALLBACK_SQL`]), deleted by turning it on (from the language's
/// counters: `entries - native`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fallbacks {
    /// `listing` rows, those of them in a series, and their `tag_listing` rows; of those, the
    /// ones whose tag counter has native entries (in the partial index `listing_counts_tag_native`,
    /// migration 0025: moving it costs two rows more).
    pub rows: i64,
    pub in_series: i64,
    pub tag_rows: i64,
    pub tags_indexed: i64,
}

impl Fallbacks {
    /// D1 rows building them writes: per row its index entries and the counter rows its
    /// triggers move (home, author, series), per tag row its entry and its counter, plus the
    /// language's `listing_fallbacks` mark. Measured factors, in tenths, rounded up.
    #[must_use]
    pub fn build_rows(&self) -> i64 {
        let tenths = W_FB_ROW * self.rows
            + W_FB_SERIES * self.in_series
            + W_FB_TAG * self.tag_rows
            + W_FB_TAG_INDEXED * self.tags_indexed;
        (tenths + 9) / 10 + 1
    }

    /// D1 rows building them reads: the published posts once (each group's probe of its row,
    /// `site_posts`), then per missing group its seeks and per row and tag row its triggers.
    #[must_use]
    pub fn build_reads(&self, site_posts: i64) -> i64 {
        let tenths = R_FB_POST * site_posts
            + R_FB_ROW * self.rows
            + R_FB_SERIES * self.in_series
            + R_FB_TAG * self.tag_rows;
        (tenths + 9) / 10
    }

    /// D1 rows deleting them writes (turning multilang on): a deleted row bills once, its index
    /// entries included; then the counter rows its triggers move; plus the language's
    /// `listing_fallbacks` mark.
    #[must_use]
    pub fn purge_rows(&self) -> i64 {
        let tenths = W_PURGE_ROW * self.rows
            + W_PURGE_SERIES * self.in_series
            + W_PURGE_TAG * self.tag_rows
            + W_PURGE_TAG_INDEXED * self.tags_indexed;
        (tenths + 9) / 10 + 1
    }

    /// D1 rows deleting them reads: the language's rows once (`lang_rows`, its home entries:
    /// the delete walks the language for `native = 0`), then each deleted row's triggers.
    #[must_use]
    pub fn purge_reads(&self, lang_rows: i64) -> i64 {
        let tenths = R_PURGE_LANG * lang_rows
            + R_PURGE_ROW * self.rows
            + R_PURGE_SERIES * self.in_series
            + R_PURGE_TAG * self.tag_rows;
        (tenths + 9) / 10
    }
}

// Fallback rows (migration 0028), fitted like the factors below on D1's `rows_written` and
// `rows_read` (tools/worker-test/multilang-fallback-budget.test.mjs).
const W_FB_ROW: i64 = 50;
const W_FB_SERIES: i64 = 20;
const W_FB_TAG: i64 = 30;
const W_FB_TAG_INDEXED: i64 = 20;
const R_FB_POST: i64 = 20;
const R_FB_ROW: i64 = 100;
const R_FB_SERIES: i64 = 30;
const R_FB_TAG: i64 = 50;
const W_PURGE_ROW: i64 = 30;
const W_PURGE_SERIES: i64 = 10;
const W_PURGE_TAG: i64 = 20;
const W_PURGE_TAG_INDEXED: i64 = 20;
const R_PURGE_LANG: i64 = 10;
const R_PURGE_ROW: i64 = 150;
const R_PURGE_SERIES: i64 = 20;
const R_PURGE_TAG: i64 = 120;

// A changed row or tag row costs less than a new one and a gone one together (see
// `bound_rows`).
const _: () = assert!(W_ROW_CHANGED + W_ROW_FLIPPED < W_ROW_NEW + W_ROW_GONE);
const _: () = assert!(W_TAG_CHANGED + W_TAG_FLIPPED < W_TAG_NEW + W_TAG_GONE);

// Per-row factors in tenths of a row, measured against D1's `rows_written` and `rows_read`
// (tools/worker-test/multilang-switch.test.mjs; the formula: docs/decisions/2026-12-01-multilang-switch.md).
// Raised by migration 0025 (its partial indexes add an entry to each native row written):
// W_ROW_NEW 55 -> 60, W_ROW_CHANGED 34 -> 44, W_ROW_FLIPPED 37 -> 46, W_TAG_CHANGED 20 -> 26.
// Refitted for migration 0028 (a frozen language holds native rows only, so nearly every row
// the thaw touches moves the partial native indexes; 12 flips at 2,000 posts, each kind of
// edit alone, tools/worker-test/multilang-fallback-budget.test.mjs's method):
// W_ROW_CHANGED 44 -> 80, W_ROW_FLIPPED 46 -> 20, W_ROW_GONE 35 -> 50, W_TAG_CHANGED 26 -> 20,
// W_TAG_NATIVE 10 split into W_TAG_NEW_NATIVE 40 and W_TAG_GONE_NATIVE 15.
const W_ROW_NEW: i64 = 60;
const W_ROW_CHANGED: i64 = 80;
const W_ROW_FLIPPED: i64 = 20;
const W_ROW_GONE: i64 = 50;
const W_TAG_NEW: i64 = 30;
const W_TAG_NEW_NATIVE: i64 = 40;
const W_TAG_GONE_NATIVE: i64 = 15;
const W_TAG_CHANGED: i64 = 20;
const W_TAG_FLIPPED: i64 = 10;
const W_TAG_GONE: i64 = 20;
const R_POST: i64 = 30;
const R_ROW: i64 = 43;
const R_TAG: i64 = 29;
const R_ROW_CHANGED: i64 = 40;
const R_TAG_CHANGED: i64 = 60;
// The rebuild from the dirty set (0022), fitted the same way on 2,000 posts with three frozen
// languages, after no edit and after 50 and 200 edits of each kind alone (dates, tags swapped,
// posts trashed, new posts): every flip within 2.1% of D1's `rows_read`.
const R_DIRTY: i64 = 1_280;
const R_DIRTY_GROUP: i64 = 100;
const R_DIRTY_ROW: i64 = 128;
const R_DIRTY_TAG: i64 = 54;
const R_DIRTY_TAG_GONE: i64 = 171;
