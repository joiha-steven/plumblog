//! What making a frozen language right again will write and read (migration 0021: `off` ->
//! `by_lang` rebuilds each frozen language as a diff). Pure: one read's SQL and the cost formula,
//! so the CLI's plan and scale tests use the same text (`#[path]` from crates/cli/tests/listing).

/// Rows a settings save writes besides the listing: the settings row and the version bump.
pub const SAVE_ROWS: i64 = 2;

/// One frozen language ?1: its rows as the rebuild would make them (`w`, `wt`: per group with a
/// listed post the group's post in ?1, else its smallest id, and that post's tags) against its
/// stored rows, counted by kind of change. The published posts once (`posts_by_date`), each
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
          WHERE o.translation_group = gs.g AND o.status = 'published' AND o.kind = 'post'))), \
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
        WHERE o.translation_group = s.grp AND o.status = 'published' AND o.kind = 'post')) AS gone \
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
          WHERE o.translation_group = gs.g AND o.status = 'published' AND o.kind = 'post'))), \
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
        WHERE o.translation_group = s.grp AND o.status = 'published' AND o.kind = 'post')) AS gone \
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
            + W_TAG_NATIVE * (self.tags_new_native + self.tags_gone_native)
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
            + (W_TAG_NEW + W_TAG_NATIVE) * wanted.1
            + (W_TAG_GONE + W_TAG_NATIVE) * stored.1;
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

// A changed row or tag row costs less than a new one and a gone one together (see
// `bound_rows`).
const _: () = assert!(W_ROW_CHANGED + W_ROW_FLIPPED < W_ROW_NEW + W_ROW_GONE);
const _: () = assert!(W_TAG_CHANGED + W_TAG_FLIPPED < W_TAG_NEW + W_TAG_GONE);

// Per-row factors in tenths of a row, measured against D1's `rows_written` and `rows_read`
// (tools/worker-test/multilang-switch.test.mjs; the formula: docs/decisions/2026-12-01-multilang-switch.md).
// Raised by migration 0025 (its partial indexes add an entry to each native row written):
// W_ROW_NEW 55 -> 60, W_ROW_CHANGED 34 -> 44, W_ROW_FLIPPED 37 -> 46, W_TAG_CHANGED 20 -> 26.
const W_ROW_NEW: i64 = 60;
const W_ROW_CHANGED: i64 = 44;
const W_ROW_FLIPPED: i64 = 46;
const W_ROW_GONE: i64 = 35;
const W_TAG_NEW: i64 = 30;
const W_TAG_NATIVE: i64 = 10;
const W_TAG_CHANGED: i64 = 26;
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
