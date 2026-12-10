//! The SQL of the reader reads (and of the admin and export listings), free of the Worker
//! runtime so a test can run `EXPLAIN QUERY PLAN` on every statement against real SQLite with
//! the migrations applied. Each doc line names the index the query is meant to use; the test
//! fails when the plan drifts.

use plumblog_store::{
    COUNT_CAP, RELATED_PER_TAG, RELATED_TAGS, ReaderFilter, TAG_COUNT_CAP, TOP_TAG_CANDIDATES,
    TOP_TAG_WINDOW, TOP_TAGS, year_bounds_in,
};

use super::comments::COMMENT_COLS;
use super::posts::{POST_COLS, SUMMARY_COLS};
use super::tag_order::READER_TAGS_COL as TAGS_COL;
use super::users::USER_COLS;

/// The post's series slug and title, NULL without one: its primary key, once, on the post page.
const SERIES_COLS: &str = "(SELECT s.slug FROM series s WHERE s.id = p.series_id), \
     (SELECT s.title FROM series s WHERE s.id = p.series_id)";

/// The cover columns, read by `read_cover`: a `LEFT JOIN media m ON m.id = p.cover_media_id`
/// (the `media` primary key, once per row; no cover is all NULL).
const COVER_COLS: &str =
    "m.id, m.r2_key, m.width, m.height, m.alt, m.variants_json, m.mime, m.bytes";

/// Every reader listing: published posts, never pages.
pub(super) const LISTED: &str = "p.status = 'published' AND p.kind = 'post'";

/// FROM and WHERE of a listing of rows (not groups): `Lang` (feeds, llms.txt) is one
/// language, `Year` every row of the year. `None` for the listings that show each translation
/// group once (see [`grouped`]) and for a year outside 1..=9999.
pub(super) fn listing_from(filter: ReaderFilter<'_>) -> Option<String> {
    Some(match filter {
        ReaderFilter::Lang(_) => format!("posts p WHERE {LISTED} AND p.lang = ?"),
        ReaderFilter::Year(y, zone) => {
            year_bounds_in(y, zone)?;
            format!("posts p WHERE {LISTED} AND p.published_at >= ? AND p.published_at < ?")
        }
        // Binds the language twice (see `represents`).
        ReaderFilter::Reps(_) => format!(
            "posts p INDEXED BY posts_by_date WHERE {LISTED} AND {}",
            represents("p", "'post'")
        ),
        // Binds the range, then the language twice.
        ReaderFilter::YearReps(y, _, zone) => {
            year_bounds_in(y, zone)?;
            format!(
                "posts p INDEXED BY posts_by_date WHERE {LISTED} AND p.published_at >= ? \
                 AND p.published_at < ? AND {}",
                represents("p", "'post'")
            )
        }
        // Binds the language, then the range: `posts_listing` (status, kind, lang, date).
        ReaderFilter::NativeYear(y, _, zone) => {
            year_bounds_in(y, zone)?;
            format!(
                "posts p INDEXED BY posts_listing WHERE {LISTED} AND p.lang = ? \
                 AND p.published_at >= ? AND p.published_at < ?"
            )
        }
        ReaderFilter::Home(_)
        | ReaderFilter::Tag(..)
        | ReaderFilter::Series(..)
        | ReaderFilter::Author(..)
        | ReaderFilter::NativeHome(_)
        | ReaderFilter::NativeTag(..)
        | ReaderFilter::NativeSeries(..)
        | ReaderFilter::NativeAuthor(..) => return None,
    })
}

/// `p` stands for its group for the bound main language, whatever its own language: it is
/// written in it, or no published row of its `kind` is in it or has a smaller id (the rule on
/// `ReaderFilter`). A group probe on `posts_group_lang`, only for the rows in other languages.
/// Binds the language twice.
pub(super) fn represents(p: &str, kind: &str) -> String {
    format!(
        "({p}.lang = ? OR NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang \
         WHERE o.translation_group = {p}.translation_group AND o.status = 'published' \
         AND o.kind = {kind} AND (o.lang = ? OR o.id < {p}.id)))"
    )
}

/// A listing that shows each translation group once (`ReaderFilter` states the rule), read
/// from migration 0019's tables, which hold the representative of every group per site
/// language: `kind` is its `listing_counts` row, `rows` its page.
pub(super) struct Grouped {
    pub kind: &'static str,
    pub rows: String,
}

/// The [`Grouped`] listing of `filter`, `None` for `Lang` and `Year`. Each page is one ordered
/// range of a covering index (named: the planner must not take another `lang` index and sort)
/// and then the page's own posts and their covers by primary key. Binds the language, the key
/// (none for a home), the limit and the offset.
pub(super) fn grouped(filter: ReaderFilter<'_>) -> Option<Grouped> {
    let (kind, keys, from, order) = match filter {
        ReaderFilter::Home(_) => (
            "home",
            "l.post_id, l.pinned, l.published_at",
            "listing l INDEXED BY listing_home WHERE l.lang = ?",
            [
                "l.pinned DESC, l.published_at DESC, l.post_id DESC",
                "k.pinned DESC, k.published_at DESC, k.post_id DESC",
            ],
        ),
        ReaderFilter::Tag(..) => (
            "tag",
            "l.post_id, l.published_at",
            "tag_listing l INDEXED BY tag_listing_page WHERE l.lang = ? AND l.tag_id = ?",
            [
                "l.published_at DESC, l.post_id DESC",
                "k.published_at DESC, k.post_id DESC",
            ],
        ),
        ReaderFilter::Author(..) => (
            "author",
            "l.post_id, l.published_at",
            "listing l INDEXED BY listing_author WHERE l.lang = ? AND l.author_id = ?",
            [
                "l.published_at DESC, l.post_id DESC",
                "k.published_at DESC, k.post_id DESC",
            ],
        ),
        // Reading order: position, then date and id.
        ReaderFilter::Series(..) => (
            "series",
            "l.post_id, l.series_position, l.published_at",
            "listing l INDEXED BY listing_series WHERE l.lang = ? AND l.series_id = ?",
            [
                "l.series_position, l.published_at, l.post_id",
                "k.series_position, k.published_at, k.post_id",
            ],
        ),
        // By_lang: the same pages over the partial indexes of migration 0025, which hold
        // only the rows written in the language (`native = 1`).
        ReaderFilter::NativeHome(_) => (
            "home",
            "l.post_id, l.pinned, l.published_at",
            "listing l INDEXED BY listing_home_native WHERE l.lang = ? AND l.native = 1",
            [
                "l.pinned DESC, l.published_at DESC, l.post_id DESC",
                "k.pinned DESC, k.published_at DESC, k.post_id DESC",
            ],
        ),
        ReaderFilter::NativeTag(..) => (
            "tag",
            "l.post_id, l.published_at",
            "tag_listing l INDEXED BY tag_listing_native WHERE l.lang = ? AND l.tag_id = ? \
             AND l.native = 1",
            [
                "l.published_at DESC, l.post_id DESC",
                "k.published_at DESC, k.post_id DESC",
            ],
        ),
        ReaderFilter::NativeAuthor(..) => (
            "author",
            "l.post_id, l.published_at",
            "listing l INDEXED BY listing_author_native WHERE l.lang = ? AND l.author_id = ? \
             AND l.native = 1",
            [
                "l.published_at DESC, l.post_id DESC",
                "k.published_at DESC, k.post_id DESC",
            ],
        ),
        ReaderFilter::NativeSeries(..) => (
            "series",
            "l.post_id, l.series_position, l.published_at",
            "listing l INDEXED BY listing_series_native WHERE l.lang = ? AND l.series_id = ? \
             AND l.native = 1 AND l.series_id IS NOT NULL",
            [
                "l.series_position, l.published_at, l.post_id",
                "k.series_position, k.published_at, k.post_id",
            ],
        ),
        ReaderFilter::Lang(_)
        | ReaderFilter::Year(..)
        | ReaderFilter::NativeYear(..)
        | ReaderFilter::Reps(_)
        | ReaderFilter::YearReps(..) => return None,
    };
    let [inner, outer] = order;
    Some(Grouped {
        kind,
        rows: format!(
            "SELECT {SUMMARY_COLS}, {TAGS_COL}, {COVER_COLS} FROM \
             (SELECT {keys} FROM {from} ORDER BY {inner} LIMIT ? OFFSET ?) k \
             CROSS JOIN posts p ON p.id = k.post_id \
             LEFT JOIN media m ON m.id = p.cover_media_id ORDER BY {outer}"
        ),
    })
}

/// The count of a [`Grouped`] listing and how many of its entries are in the page's language
/// (none: a tag, series or author page is a 404 there): one counter row by primary key. No
/// row (a language the site does not list, or nothing ever listed) is 0. Binds the kind, the
/// language and the key (0 for a home).
pub(super) const GROUPED_COUNT: &str =
    "SELECT entries, native FROM listing_counts WHERE kind = ? AND lang = ? AND key_id = ?";

/// [`GROUPED_COUNT`] for the `by_lang` listings: the entries written in the language, twice (the
/// second column is the 404 test, as above), so both read the same one counter row.
pub(super) const NATIVE_COUNT: &str =
    "SELECT native, native FROM listing_counts WHERE kind = ? AND lang = ? AND key_id = ?";

/// The count of a listing of rows: a covering index (`posts_home`, `posts_by_date`).
pub(super) fn count(from: &str) -> String {
    format!("SELECT COUNT(*) FROM {from}")
}

/// Posts per status (admin sidebar and list pills), any status, each count stopping at
/// `COUNT_CAP`: one row of four capped sub-counts, each a range of `posts_listing` (status,
/// kind, lang) read from the index alone and at most `COUNT_CAP` entries, so a huge site costs
/// at most 4 x `COUNT_CAP` rows read, not one per post. Without a kind it names both kinds, so
/// a language filter is still a seek per kind, never a walk over the other languages. Named
/// explicitly: without it the planner may take `posts_admin` (status, then table reads).
/// Binds the kind (when given) and the language (when given), once per status.
///
/// With `groups` the live statuses count translation groups (a row of the admin list): a post
/// not preceded by a version of its group in the same status. The same `kind` and `lang`
/// binds repeat for the probe (`posts_group_lang`, one entry per language), so the cost is the
/// capped range plus at most one probe per entry counted; the trash still counts versions.
pub(super) fn post_counts(kind: bool, lang: bool, groups: bool) -> String {
    let mut wh = String::from(if kind {
        " AND kind = ?"
    } else {
        " AND kind IN ('post', 'page')"
    });
    if lang {
        wh.push_str(" AND lang = ?");
    }
    let one = |status: &str| {
        let first = if groups && status != "trashed" {
            format!(
                " AND NOT EXISTS (SELECT 1 FROM posts x INDEXED BY posts_group_lang \
                 WHERE x.translation_group = posts.translation_group AND x.id < posts.id \
                 AND x.status = '{status}'{})",
                wh.replace(" kind", " x.kind").replace(" lang", " x.lang")
            )
        } else {
            String::new()
        };
        format!(
            "(SELECT COUNT(*) FROM (SELECT 1 FROM posts INDEXED BY posts_listing \
             WHERE status = '{status}'{wh}{first} LIMIT {COUNT_CAP}))"
        )
    };
    format!(
        "SELECT {}, {}, {}, {}",
        one("draft"),
        one("scheduled"),
        one("published"),
        one("trashed")
    )
}

/// The sidebar's recent, frequent tags (`TaxonomyStore::top_tags`), one statement, bounded
/// whatever the site's size: the `TOP_TAG_WINDOW` newest links (`post_tags` primary key
/// backwards), of which only posts of kind `post` not in the trash count (each by primary key);
/// the `TOP_TAG_CANDIDATES` tags seen most there, ties by tag id (a TEMP B-TREE over those
/// few rows); each tag by primary key, counted over its newest `TAG_COUNT_CAP` + 1 links
/// (`post_tags_tag` backwards, each post by primary key). One correlated subquery answers
/// both numbers as `links * PACK + posts` (both at most `TAG_COUNT_CAP` + 1), so the links
/// are read once. The first column is the number of tags, read up to `TOP_TAGS` + 1, so
/// "more tags" is known even when no tag is used. Worst case rows read: `TOP_TAGS` + 1 +
/// 2 x `TOP_TAG_WINDOW` + `TOP_TAG_CANDIDATES` x (1 + 2 x (`TAG_COUNT_CAP` + 1)), about 2,850.
pub(super) fn top_tags() -> String {
    let links = TAG_COUNT_CAP + 1;
    let total = TOP_TAGS + 1;
    format!(
        "SELECT b.total, c.id, c.slug, c.name, c.section_order, c.packed FROM \
         (SELECT COUNT(*) AS total FROM (SELECT 1 FROM tags LIMIT {total})) b \
         LEFT JOIN (SELECT t.id, t.slug, t.name, t.section_order, \
           (SELECT COUNT(*) * {PACK} + COUNT(p.id) FROM \
             (SELECT post_id FROM post_tags WHERE tag_id = t.id ORDER BY post_id DESC LIMIT {links}) l \
             LEFT JOIN posts p ON p.id = l.post_id AND p.kind = 'post' AND p.status <> 'trashed') \
             AS packed \
          FROM (SELECT w.tag_id FROM \
             (SELECT post_id, tag_id FROM post_tags ORDER BY post_id DESC, tag_id DESC LIMIT {TOP_TAG_WINDOW}) w \
             CROSS JOIN posts wp ON wp.id = w.post_id WHERE wp.kind = 'post' AND wp.status <> 'trashed' \
             GROUP BY w.tag_id ORDER BY COUNT(*) DESC, w.tag_id LIMIT {TOP_TAG_CANDIDATES}) h \
          CROSS JOIN tags t ON t.id = h.tag_id) c ON 1"
    )
}

/// `top_tags` packs a tag's links and posts into one integer: `links * PACK + posts`.
pub(super) const PACK: i64 = 1024;

/// One page of a listing of rows ([`listing_from`]), newest first. The inner query pages over
/// the index alone (ids and sort keys); only the page's rows are then read in full, with their
/// tags and covers.
pub(super) fn rows(from: &str) -> String {
    format!(
        "SELECT {SUMMARY_COLS}, {TAGS_COL}, {COVER_COLS} FROM \
         (SELECT p.id, p.published_at FROM {from} \
          ORDER BY p.published_at DESC, p.id DESC LIMIT ? OFFSET ?) k \
         CROSS JOIN posts p ON p.id = k.id \
         LEFT JOIN media m ON m.id = p.cover_media_id ORDER BY k.published_at DESC, k.id DESC"
    )
}

/// A post page: `posts_lang_slug`, then the tags through the `post_tags` primary key, the
/// series through the `series` primary key, the author through the `users` primary key (only
/// id, slug and display name) and the cover through the `media` primary key (LEFT JOIN: no
/// cover is all NULL).
pub(super) fn post() -> String {
    format!(
        "SELECT {POST_COLS}, {TAGS_COL}, {SERIES_COLS}, u.id, u.slug, u.display_name, \
         {COVER_COLS} \
         FROM posts p JOIN users u ON u.id = p.author_id \
         LEFT JOIN media m ON m.id = p.cover_media_id \
         WHERE p.lang = ? AND p.slug = ? AND p.status = 'published'"
    )
}

/// A translation group: `posts_group_lang`, named explicitly because without ANALYZE the
/// planner prefers `posts_admin` (status) and reads every published row.
pub(super) const TRANSLATIONS: &str = "SELECT lang, slug, title FROM posts \
     INDEXED BY posts_group_lang WHERE translation_group = ? AND status = 'published' \
     ORDER BY lang";

/// The published versions of the groups of `n` published posts (`?` each), unordered: each post
/// by primary key (`+p.status`: see the plan test), its group by `posts_group_lang`.
pub(super) fn versions(n: usize) -> String {
    let marks = vec!["?"; n].join(", ");
    format!(
        "SELECT p.id, v.lang, v.slug, v.title FROM posts p JOIN posts v INDEXED BY posts_group_lang \
         ON v.translation_group = p.translation_group AND v.status = 'published' \
         WHERE p.id IN ({marks}) AND +p.status = 'published'"
    )
}

/// Both neighbours: two LIMIT 1 range reads on `posts_listing` (lang, then date).
pub(super) fn neighbours() -> String {
    let side = |cmp: &str, order: &str, tag: &str| {
        format!(
            "SELECT * FROM (SELECT '{tag}', p.lang, p.slug, p.title \
             FROM posts me JOIN posts p ON {LISTED} AND p.lang = me.lang \
             AND (p.published_at, p.id) {cmp} (me.published_at, me.id) \
             WHERE me.id = ? AND me.status = 'published' AND me.kind = 'post' \
             ORDER BY p.published_at {order}, p.id {order} LIMIT 1)"
        )
    };
    format!(
        "{} UNION ALL {}",
        side("<", "DESC", "older"),
        side(">", "ASC", "newer")
    )
}

/// Years with a post: a covering scan of `posts_by_date`. '%Y' of ms / 1000.0 is the UTC year,
/// agreeing with `plumblog_store::year_of` at the Jan 1 edges (contract case). Posts outside
/// years 1..=9999 are left out (strftime answers NULL there), as `ReaderFilter::Year` does.
/// The DISTINCT/ORDER BY run on the few years, so a TEMP B-TREE here is small by design.
pub(super) fn years(offset: i32) -> String {
    format!(
        "SELECT DISTINCT CAST(strftime('%Y', p.published_at / 1000.0 + {offset}, 'unixepoch') \
         AS INTEGER) AS y FROM posts p WHERE {LISTED} \
         AND p.published_at >= ? AND p.published_at < ? ORDER BY y DESC"
    )
}

/// [`years`] keeping the posts that represent their group for the main language. Binds the
/// range, then the language twice.
pub(super) fn years_reps(offset: i32) -> String {
    format!(
        "SELECT DISTINCT CAST(strftime('%Y', p.published_at / 1000.0 + {offset}, 'unixepoch') \
         AS INTEGER) AS y FROM posts p INDEXED BY posts_by_date WHERE {LISTED} \
         AND p.published_at >= ? AND p.published_at < ? AND {} ORDER BY y DESC",
        represents("p", "'post'")
    )
}

/// [`neighbours`] among the representatives for the main language, whatever their own
/// language: two LIMIT 1 walks of `posts_by_date` that stop at the first representative. Binds,
/// per side, the language twice and then the post.
pub(super) fn neighbours_reps() -> String {
    let side = |cmp: &str, order: &str, tag: &str| {
        format!(
            "SELECT * FROM (SELECT '{tag}', p.lang, p.slug, p.title \
             FROM posts me JOIN posts p INDEXED BY posts_by_date ON {LISTED} AND {} \
             AND (p.published_at, p.id) {cmp} (me.published_at, me.id) \
             WHERE me.id = ? AND me.status = 'published' AND me.kind = 'post' \
             ORDER BY p.published_at {order}, p.id {order} LIMIT 1)",
            represents("p", "'post'")
        )
    };
    format!(
        "{} UNION ALL {}",
        side("<", "DESC", "older"),
        side(">", "ASC", "newer")
    )
}

/// Feed: the newest posts of one language, bodies and tags included, on `posts_listing`.
pub(super) fn feed() -> String {
    format!(
        "SELECT {POST_COLS}, {TAGS_COL} FROM posts p WHERE {LISTED} AND p.lang = ? \
         ORDER BY p.published_at DESC, p.id DESC LIMIT ?"
    )
}

/// Sitemap: the newest posts and the newest pages, each an ordered read of `posts_by_date`
/// (one `kind` per arm, so no sort); the caller merges them by (`published_at`, id).
pub(super) fn sitemap() -> String {
    let arm = |kind: &str| {
        format!(
            "SELECT * FROM (SELECT p.lang, p.slug, p.updated_at, p.translation_group, \
             p.published_at, p.id, p.kind = 'page' \
             FROM posts p WHERE p.status = 'published' \
             AND p.kind = '{kind}' ORDER BY p.published_at DESC, p.id DESC LIMIT ?)"
        )
    };
    format!("{} UNION ALL {}", arm("post"), arm("page"))
}

/// The languages that have a row, one `posts_lang_slug` seek each (a loose index scan: the
/// next language after the last), so a lookup by slug alone never reads every post.
const LANGS: &str = "WITH RECURSIVE langs(l) AS (SELECT MIN(lang) FROM posts UNION ALL \
     SELECT (SELECT MIN(lang) FROM posts WHERE lang > langs.l) FROM langs WHERE l IS NOT NULL)";

/// The post or page standing at `/<slug>` while `multilang` is off (`ReaderStore::reader_post_rep`),
/// with the columns of [`post`]. One `posts_lang_slug` seek per language, each row kept when it
/// represents its group ([`represents`]); the main language's row first. Binds the slug, then
/// the main language three times.
pub(super) fn post_rep() -> String {
    format!(
        "{LANGS} SELECT {POST_COLS}, {TAGS_COL}, {SERIES_COLS}, u.id, u.slug, u.display_name, \
         m.id, m.r2_key, m.width, m.height, m.alt, m.variants_json, m.mime, m.bytes \
         FROM langs CROSS JOIN posts p INDEXED BY posts_lang_slug \
         ON p.lang = langs.l AND p.slug = ? \
         JOIN users u ON u.id = p.author_id LEFT JOIN media m ON m.id = p.cover_media_id \
         WHERE p.status = 'published' AND {} \
         ORDER BY p.lang = ? DESC, p.id LIMIT 1",
        represents("p", "p.kind")
    )
}

/// The representative of the group of the post at `(lang, slug)`: the group's row in the main
/// language, else its smallest id, of the same kind. Binds the language and slug, then the
/// main language.
pub(super) const REP_LINK: &str = "SELECT r.lang, r.slug, r.title FROM posts p \
     CROSS JOIN posts r INDEXED BY posts_group_lang ON r.translation_group = p.translation_group \
     WHERE p.lang = ? AND p.slug = ? AND p.status = 'published' AND r.status = 'published' \
     AND r.kind = p.kind ORDER BY r.lang = ? DESC, r.id LIMIT 1";

/// [`feed`] over the representatives for the main language: the newest groups once each, an
/// ordered walk of `posts_by_date` that probes the group of every row in another language.
/// Binds the language twice, then the limit.
pub(super) fn feed_reps() -> String {
    format!(
        "SELECT {POST_COLS}, {TAGS_COL} FROM posts p INDEXED BY posts_by_date \
         WHERE {LISTED} AND {} ORDER BY p.published_at DESC, p.id DESC LIMIT ?",
        represents("p", "'post'")
    )
}

/// Reader search: FTS5 `MATCH` first, then each hit's post by its integer primary key, kept
/// when it represents its group in the bound language (the rule on `ReaderFilter`, over
/// published posts and pages, so not migration 0019's `listing`, which ranks posts only). A
/// hit in that language always does (one row per group and language): no further read. Any
/// other hit probes its own group (a row per language) on `posts_group_lang`: is another
/// candidate in the language or older. Named because the D1 planner took `posts_admin
/// (status)` for a group lookup and read every published row. A `listing` lookup first (one
/// row per hit) and the probe only for pages and fallbacks read more on D1 (3,472 rows
/// against 3,372 on the selftest's site): the probe alone decides a hit as cheaply. CROSS
/// JOIN fixes the order: without it the planner (no ANALYZE on D1) drives from `posts_admin`
/// and runs one MATCH per published post. The only TEMP B-TREE sorts the kept hits (see `capped`).
/// Binds the query, the language [`SEARCH_LANG_BINDS`] times, then the limit.
pub(super) fn search() -> String {
    capped(
        "(p.lang = ? OR NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang \
         WHERE o.translation_group = p.translation_group AND (o.lang = ? OR o.id < p.id) \
         AND o.status = 'published'))",
    )
}

/// [`search`] for `by_lang`: only posts and pages written in the language, so no group probe.
/// Binds the query, the language, then the limit.
pub(super) fn search_native() -> String {
    capped("p.lang = ?")
}

/// The hits of the MATCH that pass `filter`, newest 1,000 by id (FTS5 walks rowids backwards;
/// the cap follows the filters: drafts and other languages use no slot), newest published first.
fn capped(filter: &str) -> String {
    format!(
        "SELECT {SUMMARY_COLS} FROM (SELECT posts_fts.rowid AS id FROM posts_fts \
         CROSS JOIN posts p ON p.id = posts_fts.rowid WHERE posts_fts MATCH ? \
         AND p.status = 'published' AND {filter} ORDER BY posts_fts.rowid DESC LIMIT 1000) h \
         CROSS JOIN posts p ON p.id = h.id ORDER BY p.published_at DESC, p.id DESC LIMIT ?"
    )
}

/// How many times [`search`] binds the language.
pub(super) const SEARCH_LANG_BINDS: usize = 2;

/// A published post or page at `(lang, slug)`: the unique `posts_lang_slug` lookup, no columns.
pub(super) fn post_exists() -> String {
    "SELECT 1 FROM posts p WHERE p.lang = ? AND p.slug = ? AND p.status = 'published' LIMIT 1"
        .to_owned()
}

/// Which of `n` languages have a published post: one `EXISTS` each on `posts_home`
/// (status, kind, lang), a covering index search that stops at the first row.
pub(super) fn langs_with_posts(n: usize) -> String {
    let values = vec!["SELECT ? AS v"; n].join(" UNION ALL ");
    format!(
        "SELECT l.v FROM ({values}) l WHERE EXISTS (SELECT 1 FROM posts p \
         WHERE {LISTED} AND p.lang = l.v)"
    )
}

/// `(SELECT ? AS v, 0 AS o) UNION ALL ...`: `n` languages, `o` keeping the caller's order.
fn lang_values(n: usize) -> String {
    (0..n)
        .map(|i| format!("SELECT ? AS v, {i} AS o"))
        .collect::<Vec<_>>()
        .join(" UNION ALL ")
}

/// Tag pages that exist: each (tag, language) stops at its first published post
/// (`post_tags_tag`, then the post). Binds the `n` languages. `tags` is read whole; the
/// sort is of the tags.
pub(super) fn tag_pages(n: usize) -> String {
    format!(
        "SELECT t.slug, t.name, l.v FROM tags t CROSS JOIN ({}) l WHERE EXISTS (SELECT 1 \
         FROM post_tags pt CROSS JOIN posts p ON p.id = pt.post_id \
         WHERE pt.tag_id = t.id AND {LISTED} AND p.lang = l.v) ORDER BY t.name, t.id, l.o",
        lang_values(n)
    )
}

/// Series pages that exist: each (series, language) stops at its first published post
/// (`posts_series`). Binds the `n` languages.
pub(super) fn series_pages(n: usize) -> String {
    format!(
        "SELECT s.slug, s.title, l.v FROM series s CROSS JOIN ({}) l WHERE EXISTS (SELECT 1 \
         FROM posts p INDEXED BY posts_series WHERE p.series_id = s.id AND {LISTED} \
         AND p.lang = l.v) ORDER BY s.title, s.id, l.o",
        lang_values(n)
    )
}

/// The tag, series and author pages of a site in one language (`ReaderStore::reader_tag_pages_reps`):
/// each taxon is kept when the main language's listing has an entry for it (one probe of the
/// listing index it is read by), whatever the language of the entry. Binds the language twice.
pub(super) fn tag_pages_reps() -> String {
    "SELECT t.slug, t.name, ? FROM tags t WHERE EXISTS (SELECT 1 FROM tag_listing l \
     INDEXED BY tag_listing_page WHERE l.lang = ? AND l.tag_id = t.id) ORDER BY t.name, t.id"
        .to_owned()
}

/// As [`tag_pages_reps`] for series.
pub(super) fn series_pages_reps() -> String {
    "SELECT s.slug, s.title, ? FROM series s WHERE EXISTS (SELECT 1 FROM listing l \
     INDEXED BY listing_series WHERE l.lang = ? AND l.series_id = s.id) ORDER BY s.title, s.id"
        .to_owned()
}

/// As [`tag_pages_reps`] for authors.
pub(super) fn author_pages_reps() -> String {
    "SELECT u.slug, u.display_name, ? FROM users u WHERE EXISTS (SELECT 1 FROM listing l \
     INDEXED BY listing_author WHERE l.lang = ? AND l.author_id = u.id) ORDER BY u.slug, u.id"
        .to_owned()
}

/// Which of `n` languages (bound first) have a post with tag `?` (bound last): one `EXISTS`
/// each on `post_tags_tag`.
pub(super) fn tag_langs(n: usize) -> String {
    format!(
        "SELECT l.v FROM ({}) l WHERE EXISTS (SELECT 1 \
         FROM post_tags pt CROSS JOIN posts p ON p.id = pt.post_id \
         WHERE pt.tag_id = ? AND {LISTED} AND p.lang = l.v) ORDER BY l.o",
        lang_values(n)
    )
}

/// As [`tag_langs`] for series `?`, on `posts_series`.
pub(super) fn series_langs(n: usize) -> String {
    format!(
        "SELECT l.v FROM ({}) l WHERE EXISTS (SELECT 1 \
         FROM posts p INDEXED BY posts_series WHERE p.series_id = ? AND {LISTED} \
         AND p.lang = l.v) ORDER BY l.o",
        lang_values(n)
    )
}

/// Tags of one language's `/tag` page (`by_lang`), with counts: the language's tag counter rows
/// (`listing_counts_tag_native`, migration 0025, which holds only rows with `native > 0`, i.e.
/// a tag page that is no 404) in index order, most posts written in the language first, then
/// the older tag, each joined to its tag by primary key. The count is the tag page's own total.
/// Reads at most `LIMIT` rows of each.
pub(super) fn tag_counts() -> String {
    "SELECT t.slug, t.name, c.native FROM listing_counts c INDEXED BY listing_counts_tag_native \
     CROSS JOIN tags t ON t.id = c.key_id WHERE c.kind = 'tag' AND c.native > 0 AND c.lang = ? \
     ORDER BY c.native DESC, c.key_id LIMIT ?"
        .to_owned()
}

/// [`tag_counts`] for a site in one language: every tag with an entry in the main language's
/// listing, not only those with a post written in it. The partial index holds just the latter,
/// so this reads the language's counter rows by primary key and sorts them: a few rows per tag,
/// never per post.
pub(super) fn tag_counts_reps() -> String {
    "SELECT t.slug, t.name, c.entries FROM listing_counts c CROSS JOIN tags t ON t.id = c.key_id \
     WHERE c.kind = 'tag' AND c.lang = ? AND c.entries > 0 \
     ORDER BY c.entries DESC, c.key_id LIMIT ?"
        .to_owned()
}

/// The tags among `n` ids (bound after the language) whose page in `lang` is no 404, with their
/// ids: each tag by primary key, then the language's counter row of it by primary key (`kind`,
/// `lang`, `key_id`). Driven from the ids: the planner would otherwise read every counter row
/// of the language off the partial index. `reps`: a site in one language, any entry of the
/// listing counts, as in [`tag_counts_reps`]; else a post written in the language, as in
/// [`tag_counts`].
pub(super) fn menu_tags(n: usize, reps: bool) -> String {
    let col = if reps { "entries" } else { "native" };
    let marks = vec!["?"; n].join(", ");
    format!(
        "SELECT t.id, t.slug, t.name FROM tags t CROSS JOIN listing_counts c \
         ON c.kind = 'tag' AND c.lang = ? AND c.key_id = t.id \
         WHERE t.id IN ({marks}) AND c.{col} > 0"
    )
}

/// As [`tag_counts_reps`] for series.
pub(super) fn series_counts_reps() -> String {
    "SELECT s.slug, s.title, s.description, c.entries FROM listing_counts c \
     CROSS JOIN series s ON s.id = c.key_id \
     WHERE c.kind = 'series' AND c.lang = ? AND c.entries > 0 \
     ORDER BY c.entries DESC, c.key_id LIMIT ?"
        .to_owned()
}

/// As [`tag_counts`] for series (`listing_counts_series_native`), joined through the `series`
/// primary key.
pub(super) fn series_counts() -> String {
    "SELECT s.slug, s.title, s.description, c.native FROM listing_counts c \
     INDEXED BY listing_counts_series_native CROSS JOIN series s ON s.id = c.key_id \
     WHERE c.kind = 'series' AND c.native > 0 AND c.lang = ? \
     ORDER BY c.native DESC, c.key_id LIMIT ?"
        .to_owned()
}

/// [`years`] with the post count of each year.
pub(super) fn year_counts(offset: i32) -> String {
    format!(
        "SELECT CAST(strftime('%Y', p.published_at / 1000.0 + {offset}, 'unixepoch') AS INTEGER) AS y, \
         COUNT(*) FROM posts p WHERE {LISTED} AND p.published_at >= ? AND p.published_at < ? \
         GROUP BY y ORDER BY y DESC"
    )
}

/// [`year_counts`] counting the posts that represent their group for the main language.
/// Binds the range, then the language twice.
pub(super) fn year_counts_reps(offset: i32) -> String {
    format!(
        "SELECT CAST(strftime('%Y', p.published_at / 1000.0 + {offset}, 'unixepoch') AS INTEGER) AS y, \
         COUNT(*) FROM posts p INDEXED BY posts_by_date WHERE {LISTED} \
         AND p.published_at >= ? AND p.published_at < ? AND {} GROUP BY y ORDER BY y DESC",
        represents("p", "'post'")
    )
}

/// [`year_counts`] for the posts written in one language (the `by_lang` archive): a range of
/// `posts_listing` (status, kind, lang, date), read from the index alone. Binds the language,
/// then the range.
pub(super) fn year_counts_native(offset: i32) -> String {
    format!(
        "SELECT CAST(strftime('%Y', p.published_at / 1000.0 + {offset}, 'unixepoch') AS INTEGER) AS y, \
         COUNT(*) FROM posts p INDEXED BY posts_listing WHERE {LISTED} AND p.lang = ? \
         AND p.published_at >= ? AND p.published_at < ? GROUP BY y ORDER BY y DESC"
    )
}

/// Per language of `n`: does it have a tagged post, a post in a series, and is there any
/// published post at all. Each is an `EXISTS` that stops at its first row; the first two are
/// one probe of the counter index each.
pub(super) fn index_presence(n: usize) -> String {
    format!(
        "SELECT l.v, {}, {}, EXISTS (SELECT 1 FROM posts p WHERE {LISTED} AND p.lang = l.v), \
         {SLUG_TAKEN} FROM ({}) l ORDER BY l.o",
        has_tagged("l.v"),
        has_series("l.v"),
        lang_values(n)
    )
}

/// Does the language `lang` (an SQL expression) have a listed post with a tag: one seek of
/// `tag_counts_lang` (`lang`, then `posts > 0`), whatever the site holds.
fn has_tagged(lang: &str) -> String {
    format!("EXISTS (SELECT 1 FROM tag_counts c WHERE c.lang = {lang} AND c.posts > 0)")
}

/// Does the language have a listed post in a series: one seek of `series_counts_lang`.
fn has_series(lang: &str) -> String {
    format!("EXISTS (SELECT 1 FROM series_counts c WHERE c.lang = {lang} AND c.posts > 0)")
}

/// An author by page slug: the unique autoindex on `users.slug`, public columns only.
pub(super) const AUTHOR: &str = "SELECT id, slug, display_name FROM users WHERE slug = ?";

/// Author pages that exist: each (user, language) stops at its first published post
/// (`posts_author_listing`, covering). Binds the `n` languages. `users` is read whole (one row
/// per user); the name column is the display name.
pub(super) fn author_pages(n: usize) -> String {
    format!(
        "SELECT u.slug, u.display_name, l.v FROM users u CROSS JOIN ({}) l WHERE EXISTS (SELECT 1 \
         FROM posts p INDEXED BY posts_author_listing WHERE p.author_id = u.id AND {LISTED} \
         AND p.lang = l.v) ORDER BY u.slug, u.id, l.o",
        lang_values(n)
    )
}

/// Whether a published post or page is stored at `/<l.v>/tag`, `/series` and `/archive` (the unique
/// `posts_lang_slug` index): such a post is served before the index page of that address.
const SLUG_TAKEN: &str = "\
     EXISTS (SELECT 1 FROM posts p WHERE p.lang = l.v AND p.slug = 'tag' \
             AND p.status = 'published'), \
     EXISTS (SELECT 1 FROM posts p WHERE p.lang = l.v AND p.slug = 'series' \
             AND p.status = 'published'), \
     EXISTS (SELECT 1 FROM posts p WHERE p.lang = l.v AND p.slug = 'archive' \
             AND p.status = 'published')";

/// Every setting and, as one more row `('p', lang, 'abcde')`, the six index flags of `?` (NULL:
/// the default language, `site_lang` when it is valid JSON, else `en`), so the settings read
/// every page makes also answers the footer links. Settings rows are `('s', key, value_json)`.
pub(super) fn settings_presence() -> String {
    format!(
        "WITH l(v) AS (SELECT COALESCE(?, (SELECT CASE WHEN json_valid(value_json) \
         THEN json_extract(value_json, '$') END FROM settings WHERE key = 'site_lang'), 'en')) \
         SELECT 's', key, value_json FROM settings \
         UNION ALL SELECT 'p', l.v, \
         CAST({} AS TEXT) || CAST({} AS TEXT) || \
         CAST({} AS TEXT) || \
         CAST(EXISTS (SELECT 1 FROM posts p WHERE p.lang = l.v AND p.slug = 'tag' \
                      AND p.status = 'published') AS TEXT) || \
         CAST(EXISTS (SELECT 1 FROM posts p WHERE p.lang = l.v AND p.slug = 'series' \
                      AND p.status = 'published') AS TEXT) || \
         CAST(EXISTS (SELECT 1 FROM posts p WHERE p.lang = l.v AND p.slug = 'archive' \
                      AND p.status = 'published') AS TEXT) FROM l",
        one_or_by_lang(&has_tagged_listed("l.v"), &has_tagged("l.v")),
        one_or_by_lang(&has_series_listed("l.v"), &has_series("l.v")),
        one_or_by_lang(
            &format!("EXISTS (SELECT 1 FROM posts p WHERE {LISTED})"),
            &format!("EXISTS (SELECT 1 FROM posts p WHERE {LISTED} AND p.lang = l.v)")
        )
    )
}

/// `one` while `multilang` is off (anything but `by_lang`), else `by_lang`.
fn one_or_by_lang(one: &str, by_lang: &str) -> String {
    format!(
        "CASE WHEN (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') \
         END FROM settings WHERE key = 'multilang') IS 'by_lang' THEN {by_lang} ELSE {one} END"
    )
}

/// A site in one language: does the language's listing have an entry with a tag, whatever the
/// entry's own language (the basis of `/tag`): one seek of `tag_listing_page`.
fn has_tagged_listed(lang: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM tag_listing t INDEXED BY tag_listing_page WHERE t.lang = {lang})"
    )
}

/// As [`has_tagged_listed`] for a series: one seek of the partial `listing_series`.
fn has_series_listed(lang: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM listing s INDEXED BY listing_series WHERE s.lang = {lang} \
         AND s.series_id IS NOT NULL)"
    )
}

/// Related posts of post `?`, bounded. For each of the post's first [`RELATED_TAGS`] tags (an
/// arm per tag: `OFFSET i` of `post_tags_order`, the post's order) the [`RELATED_PER_TAG`] last created
/// posts with the tag (`post_tags_tag` read backwards, a LIMIT); those candidates are looked up
/// by primary key, filtered (published post, same language, not a translation), grouped per post
/// and ranked by shared tags, then date. Binds the post id once per arm, once for the post
/// itself, then the limit. A tag on 2,000 posts reads as many rows as one on 40.
pub(super) fn related() -> String {
    related_from("p.lang = me.lang")
}

/// [`related`] over the representatives for the main language, whatever their language. Binds
/// the post id once per arm and for the post itself, then the language twice, then the limit.
pub(super) fn related_reps() -> String {
    related_from(&represents("p", "'post'"))
}

fn related_from(candidate: &str) -> String {
    let arm = |i: usize| {
        format!(
            "SELECT * FROM (SELECT pt.post_id FROM post_tags pt WHERE pt.tag_id = \
             (SELECT tag_id FROM post_tags WHERE post_id = ? ORDER BY position, tag_id \
             LIMIT 1 OFFSET {i}) \
             ORDER BY pt.post_id DESC LIMIT {RELATED_PER_TAG})"
        )
    };
    let arms = (0..RELATED_TAGS)
        .map(arm)
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    format!(
        "SELECT p.lang, p.slug, p.title, p.published_at FROM posts me \
         CROSS JOIN ({arms}) c CROSS JOIN posts p ON p.id = c.post_id \
         WHERE me.id = ? AND me.status = 'published' AND me.kind = 'post' AND {LISTED} \
         AND {candidate} AND p.translation_group != me.translation_group \
         GROUP BY p.id ORDER BY COUNT(*) DESC, p.published_at DESC, p.id DESC LIMIT ?"
    )
}

/// As [`tag_langs`] for author `?`, on `posts_author_listing`.
pub(super) fn author_langs(n: usize) -> String {
    format!(
        "SELECT l.v FROM ({}) l WHERE EXISTS (SELECT 1 \
         FROM posts p INDEXED BY posts_author_listing WHERE p.author_id = ? AND {LISTED} \
         AND p.lang = l.v) ORDER BY l.o",
        lang_values(n)
    )
}

/// A page of series by slug: `slug > ?` then `LIMIT ?` walk the slug's unique
/// autoindex in order, with no sort and no scan. The first page binds `''`, which sorts
/// before every slug (a slug is never empty).
pub(super) fn taxonomy_page(table: &str, cols: &str) -> String {
    format!("SELECT {cols} FROM {table} WHERE slug > ? ORDER BY slug LIMIT ?")
}

/// A page of tags in display-name order after a cursor `(sort_key, id)`, binds
/// `key, id, key, limit`: the rest of the cursor's key by id, then the later keys, merged in
/// `(sort_key, id)` order. Two index ranges of `tags_sort_key` (migration 0015), no sort. A row
/// value `(sort_key, id) > (?, ?)` would seek on the key only and step through every row that
/// ties with it (all not-yet-backfilled rows share `''`). `cols`, then `sort_key` last (the
/// next cursor).
pub(super) fn tags_by_name(cols: &str) -> String {
    format!(
        "SELECT {cols}, sort_key FROM tags WHERE sort_key = ? AND id > ? \
         UNION ALL SELECT {cols}, sort_key FROM tags WHERE sort_key > ? \
         ORDER BY sort_key, id LIMIT ?"
    )
}

/// Published listed posts of a tag or series, summed over languages, read from the counter
/// rows (migration 0016) by their primary key; no row means 0. Never touches posts or links.
pub(super) fn counted(table: &str, key: &str, outer: &str) -> String {
    format!("COALESCE((SELECT SUM(posts) FROM {table} c WHERE c.{key} = {outer}.id), 0)")
}

/// The tag columns of an admin list plus the post count (right after them).
pub(super) fn tag_cols_counted(cols: &str) -> String {
    format!("{cols}, {}", counted("tag_counts", "tag_id", "tags"))
}

/// The series columns of an admin list plus the post count (last column).
pub(super) fn series_cols_counted(cols: &str) -> String {
    format!(
        "{cols}, {}",
        counted("series_counts", "series_id", "series")
    )
}

/// Tags most used first, then display-name order, `LIMIT ? OFFSET ?`. Reads every tag and its
/// counter rows (tags x languages), sorts them, and returns the page: bounded by the number of
/// tags, never by posts. `cols`: the tag columns; the count follows them.
pub(super) fn tags_by_posts(cols: &str) -> String {
    format!(
        "SELECT {} AS n FROM tags ORDER BY n DESC, sort_key, id LIMIT ? OFFSET ?",
        tag_cols_counted(cols)
    )
}

/// As [`tags_by_posts`] for series; ties by slug.
pub(super) fn series_by_posts(cols: &str) -> String {
    format!(
        "SELECT {} AS n FROM series ORDER BY n DESC, slug LIMIT ? OFFSET ?",
        series_cols_counted(cols)
    )
}

/// Every comment by id after a cursor id (0 = from the start), for export: a range of the
/// primary key, so a page reads its own rows plus one, however many are spam. No status
/// filter: `status` leads no index that also orders by id.
pub(super) fn comments_by_id() -> String {
    format!("SELECT {COMMENT_COLS} FROM comments WHERE id > ? ORDER BY id LIMIT ?")
}

/// Every user by id after a cursor id (0 = from the start): a range of the primary key.
pub(super) fn users_by_id() -> String {
    format!("SELECT {USER_COLS} FROM users WHERE id > ? ORDER BY id LIMIT ?")
}

#[cfg(test)]
pub(in crate::d1) mod plans {
    use super::*;
    use plumblog_model::zone::Zone;
    use plumblog_model::{SeriesId, TagId};
    use plumblog_store::year_bounds;
    use rusqlite::{Connection, params_from_iter, types::Value};

    /// The migrations in order, in real SQLite, with no rows and no ANALYZE: the planner
    /// knows only the schema, like a fresh D1.
    pub(in crate::d1) fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for sql in [
            include_str!("../../../../migrations/0001_init.sql"),
            include_str!("../../../../migrations/0002_auth.sql"),
            include_str!("../../../../migrations/0003_webhook_deliveries.sql"),
            include_str!("../../../../migrations/0004_comment_html.sql"),
            include_str!("../../../../migrations/0005_token_read_scope.sql"),
            include_str!("../../../../migrations/0006_reader_indexes.sql"),
            include_str!("../../../../migrations/0007_media_sha256.sql"),
            include_str!("../../../../migrations/0008_post_client_id.sql"),
            include_str!("../../../../migrations/0009_theme_spring.sql"),
            include_str!("../../../../migrations/0012_posts_author_listing.sql"),
            include_str!("../../../../migrations/0015_tag_sort_key.sql"),
            include_str!("../../../../migrations/0016_taxon_counts.sql"),
            include_str!("../../../../migrations/0017_post_excerpt_auto.sql"),
            include_str!("../../../../migrations/0019_listing.sql"),
            include_str!("../../../../migrations/0021_multilang.sql"),
            include_str!("../../../../migrations/0022_multilang_dirty.sql"),
            include_str!("../../../../migrations/0023_post_word_goal.sql"),
            include_str!("../../../../migrations/0024_posts_scheduled.sql"),
            include_str!("../../../../migrations/0025_listing_native.sql"),
            include_str!("../../../../migrations/0028_listing_no_fallback.sql"),
        ] {
            c.execute_batch(sql).unwrap();
        }
        // The columns of 0041 the comment statements name (its trigger needs a later `site`
        // than this schema has).
        c.execute_batch(
            "ALTER TABLE comments ADD COLUMN commenter_id INTEGER; \
             ALTER TABLE comments ADD COLUMN author_user_id INTEGER; \
             ALTER TABLE comments ADD COLUMN reply_to_id INTEGER; \
             ALTER TABLE comments ADD COLUMN edited_at INTEGER; \
             ALTER TABLE comments ADD COLUMN edit_locked INTEGER NOT NULL DEFAULT 0;",
        )
        .unwrap();
        // The tag order and section column of 0042 the reads name (its triggers need a later `site`).
        c.execute_batch(
            "ALTER TABLE post_tags ADD COLUMN position INTEGER NOT NULL DEFAULT 0; \
             CREATE INDEX post_tags_order ON post_tags (post_id, position, tag_id); \
             ALTER TABLE tags ADD COLUMN section_order INTEGER; \
             CREATE INDEX tags_section ON tags (section_order, id) \
               WHERE section_order IS NOT NULL;",
        )
        .unwrap();
        // Rows, so the plan is the one a site with posts gets (no ANALYZE: D1 has none to
        // offer): 2,000 published posts in 1,000 two-language groups, some pages and drafts.
        c.execute_batch(
            "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
             VALUES (1, 'u', 'u', 'U', 'owner', 0, 0); \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000) \
             INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, \
             author_id, title, markdown, html, created_at, updated_at) \
             SELECT CASE WHEN i % 50 = 0 THEN 'page' ELSE 'post' END, (i + 1) / 2, \
             CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, 's' || i, \
             CASE WHEN i % 10 = 0 THEN 'draft' ELSE 'published' END, i * 1000, 1, 't', 'm', 'h', \
             i, i FROM n;",
        )
        .unwrap();
        c
    }

    /// The `detail` lines of `EXPLAIN QUERY PLAN <sql>`.
    pub(in crate::d1) fn plan(c: &Connection, sql: &str) -> Vec<String> {
        let n = sql.matches('?').count();
        let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let args = std::iter::repeat_n(Value::Integer(1), n);
        st.query_map(params_from_iter(args), |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// `want`: every fragment must appear in the plan (an index name, `COVERING`).
    /// `temp`: whether a TEMP B-TREE is expected (a sort or DISTINCT on a small set).
    fn check(c: &Connection, name: &str, sql: &str, want: &[&str], temp: bool) {
        check_scans(c, name, sql, want, temp, &[]);
    }

    /// `check`, allowing a full scan of the named tables (`tags` is read whole, by design).
    fn check_scans(
        c: &Connection,
        name: &str,
        sql: &str,
        want: &[&str],
        temp: bool,
        scans: &[&str],
    ) {
        let lines = plan(c, sql);
        let all = lines.join("\n");
        for w in want {
            assert!(all.contains(w), "{name}: plan lacks {w:?}:\n{all}");
        }
        assert_eq!(
            all.contains("TEMP B-TREE"),
            temp,
            "{name}: TEMP B-TREE:\n{all}"
        );
        // A scan of `posts` or `tags` itself is a full table read; only the page's own row
        // keys (the `k` co-routine) and LIMIT 1 subqueries are scanned in full.
        for l in &lines {
            assert!(
                !(l.starts_with("SCAN")
                    && !l.contains("INDEX")
                    && l != "SCAN k"
                    && !scans.iter().any(|t| l == &format!("SCAN {t}"))
                    && !l.starts_with("SCAN (subquery")),
                "{name}: full scan {l:?}:\n{all}"
            );
        }
    }

    /// `get_post_with_tag_names` (d1/posts.rs): one statement, the post by primary key and each
    /// tag by primary key; every pair comes back whole even when names hold commas or quotes.
    #[test]
    fn post_with_tag_names_reads_tags_by_key() {
        let c = db();
        let sql = super::super::posts::post_with_tag_names_sql();
        check(
            &c,
            "get_post_with_tag_names",
            &sql,
            &[
                "SEARCH pt USING COVERING INDEX post_tags_order (post_id=?)",
                "SEARCH t USING INTEGER PRIMARY KEY",
            ],
            false,
        );
        c.execute_batch(
            "INSERT INTO tags (id, slug, name) VALUES (7, 'a', 'Cats, dogs'), (3, 'b', 'He said \"hi\"'), \
             (9, 'c', 'A' || char(30) || 'B' || char(31) || 'C' || char(10) || 'D'); \
             INSERT INTO post_tags (post_id, tag_id) VALUES (1, 7), (1, 3), (1, 9);",
        )
        .unwrap();
        let pairs: String = c
            .query_row(&sql, [1], |r| r.get(r.as_ref().column_count() - 1))
            .unwrap();
        let ids = [
            plumblog_model::TagId(3),
            plumblog_model::TagId(7),
            plumblog_model::TagId(9),
        ];
        assert_eq!(
            super::super::posts::parse_tag_names(&pairs, &ids).unwrap(),
            ["He said \"hi\"", "Cats, dogs", "A\u{1e}B\u{1f}C\nD"]
        );
        let parse = super::super::posts::parse_tag_names;
        assert!(parse("", &[]).unwrap().is_empty());
        assert!(parse("[]", &[]).unwrap().is_empty());
        for broken in [
            "3",
            "[{\"id\":3}]",
            "[{\"id\":\"x\",\"name\":\"A\"}]",
            "[{\"id\":4,\"name\":\"A\"}]",
        ] {
            assert!(parse(broken, &ids).is_err(), "{broken:?}");
        }
    }

    /// `find_client_post` (d1/posts.rs) and the partial unique index behind the create replay.
    #[test]
    fn client_id_lookup_uses_its_index_and_is_unique_per_author() {
        let c = db();
        check(
            &c,
            "find_client_post",
            "SELECT id FROM posts WHERE author_id = ? AND client_id = ?",
            &["posts_author_client"],
            false,
        );
        c.execute_batch(
            "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
             VALUES (2, 'v', 'v', 'V', 'writer', 0, 0); \
             INSERT INTO posts (kind, translation_group, lang, slug, status, author_id, title, \
             markdown, html, created_at, updated_at, client_id) \
             VALUES ('post', 5001, 'en', 'k1', 'draft', 1, 't', 'm', 'h', 0, 0, 'key'), \
             ('post', 5002, 'fr', 'k2', 'draft', 2, 't', 'm', 'h', 0, 0, 'key');",
        )
        .unwrap();
        let again = c.execute(
            "INSERT INTO posts (kind, translation_group, lang, slug, status, author_id, title, \
             markdown, html, created_at, updated_at, client_id) \
             VALUES ('post', 5003, 'de', 'k3', 'draft', 1, 't', 'm', 'h', 0, 0, 'key')",
            [],
        );
        assert!(
            again
                .unwrap_err()
                .to_string()
                .contains("UNIQUE constraint failed"),
            "one author, one key"
        );
    }

    /// Pages in `by_lang` (decision 2026-12-05-by-lang-strict) read the partial indexes of migration
    /// 0025 as one ordered range, covering, no TEMP B-TREE; the count is one counter row. A
    /// year of one language is a range of `posts_listing`, and search drops the group probe.
    /// Reading the full `lang` index instead (dropping `native = 1` and the partial index) makes
    /// the page filter `native` row by row, and this test fails: it names the partial index.
    #[test]
    fn native_listings_read_one_ordered_index_range() {
        let c = db();
        for (name, f, index) in [
            (
                "native home",
                ReaderFilter::NativeHome("en"),
                "SEARCH l USING COVERING INDEX listing_home_native (lang=?)",
            ),
            (
                "native tag",
                ReaderFilter::NativeTag(TagId(1), "en"),
                "SEARCH l USING COVERING INDEX tag_listing_native (lang=? AND tag_id=?)",
            ),
            (
                "native series",
                ReaderFilter::NativeSeries(SeriesId(1), "en"),
                "SEARCH l USING COVERING INDEX listing_series_native (lang=? AND series_id=?)",
            ),
            (
                "native author",
                ReaderFilter::NativeAuthor(plumblog_model::UserId(1), "en"),
                "SEARCH l USING COVERING INDEX listing_author_native (lang=? AND author_id=?)",
            ),
        ] {
            let sql = grouped(f).unwrap().rows;
            println!("{name}:\n{}", plan(&c, &sql).join("\n"));
            check(
                &c,
                name,
                &sql,
                &[
                    index,
                    "SEARCH p USING INTEGER PRIMARY KEY (rowid=?)",
                    "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)",
                ],
                false,
            );
        }
        check(
            &c,
            "native count",
            NATIVE_COUNT,
            &["SEARCH listing_counts USING PRIMARY KEY (kind=? AND lang=? AND key_id=?)"],
            false,
        );
        let year = listing_from(ReaderFilter::NativeYear(2026, "en", Zone::UTC)).unwrap();
        check(
            &c,
            "native year rows",
            &rows(&year),
            &[
                "posts_listing",
                "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)",
            ],
            false,
        );
        check(
            &c,
            "native year counts",
            &year_counts_native(0),
            &[
                "COVERING INDEX posts_listing (status=? AND kind=? AND lang=? AND published_at>? AND published_at<?)",
            ],
            true,
        );
        // Search: FTS first, each hit by primary key, no group probe on `posts`.
        let all = plan(&c, &search_native()).join("\n");
        assert!(!all.contains("posts_group_lang"), "no group probe:\n{all}");
    }

    /// Home, tag, series and author pages (each translation group once): the page is one
    /// ordered range of its covering index on migration 0019's tables, then the page's posts
    /// by primary key; no TEMP B-TREE (the tag page sorted every tagged post before), no read
    /// of `posts` beyond the page. A language home (`/vi/`) is the same SQL as `/`. The count
    /// is one counter row by primary key.
    #[test]
    fn grouped_listings_read_one_ordered_index_range() {
        let c = db();
        let g = |f| grouped(f).unwrap().rows;
        assert_eq!(
            g(ReaderFilter::Home("vi")),
            g(ReaderFilter::Home("en")),
            "one SQL text for every language's home"
        );
        for (name, f, index) in [
            (
                "rows home",
                ReaderFilter::Home("en"),
                "SEARCH l USING COVERING INDEX listing_home (lang=?)",
            ),
            (
                "rows tag",
                ReaderFilter::Tag(TagId(1), "en"),
                "SEARCH l USING COVERING INDEX tag_listing_page (lang=? AND tag_id=?)",
            ),
            (
                "rows series",
                ReaderFilter::Series(SeriesId(1), "en"),
                "SEARCH l USING COVERING INDEX listing_series (lang=? AND series_id=?)",
            ),
            (
                "rows author",
                ReaderFilter::Author(plumblog_model::UserId(1), "en"),
                "SEARCH l USING COVERING INDEX listing_author (lang=? AND author_id=?)",
            ),
        ] {
            let sql = g(f);
            println!("{name}:\n{}", plan(&c, &sql).join("\n"));
            check(
                &c,
                name,
                &sql,
                &[
                    index,
                    "SEARCH p USING INTEGER PRIMARY KEY (rowid=?)",
                    // Each row's cover: one `media` primary-key read, never a scan.
                    "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)",
                ],
                false,
            );
        }
        println!("count:\n{}", plan(&c, GROUPED_COUNT).join("\n"));
        check(
            &c,
            "count",
            GROUPED_COUNT,
            &["SEARCH listing_counts USING PRIMARY KEY (kind=? AND lang=? AND key_id=?)"],
            false,
        );
        // Feeds (one language) keep `posts_listing` and its covering count.
        let lang = listing_from(ReaderFilter::Lang("en")).unwrap();
        check(
            &c,
            "rows lang",
            &rows(&lang),
            &[
                "posts_listing",
                "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)",
            ],
            false,
        );
        check(
            &c,
            "count lang",
            &count(&lang),
            &["COVERING INDEX posts_home (status=? AND kind=? AND lang=?)"],
            false,
        );
    }

    /// Search reads the FTS5 hits, then their posts by primary key: no scan of `posts`. A
    /// hit in another language probes its own group, never a scan.
    #[test]
    fn search_matches_first_then_reads_posts_by_primary_key() {
        let c = db();
        let sql = search();
        assert_eq!(sql.matches('?').count(), SEARCH_LANG_BINDS + 2);
        let lines = plan(&c, &sql);
        let all = lines.join("\n");
        println!("search:\n{all}");
        assert_eq!(
            lines[1], "SCAN posts_fts VIRTUAL TABLE INDEX 192:M2",
            "MATCH first, newest rowids first (192 = DESC):\n{all}"
        );
        for want in [
            "SEARCH p USING INTEGER PRIMARY KEY (rowid=?)",
            "SEARCH o USING INDEX posts_group_lang (translation_group=?)",
        ] {
            assert!(all.contains(want), "{want}:\n{all}");
        }
        assert!(
            !lines.iter().any(|l| l == "SCAN p"),
            "no scan of posts:\n{all}"
        );
        assert_eq!(
            lines.iter().filter(|l| l.contains("TEMP B-TREE")).count(),
            1,
            "one sort of the hits:\n{all}"
        );
    }

    /// The language-home helpers: a point lookup, and one covering `EXISTS` per language.
    #[test]
    fn language_home_helpers_use_their_indexes() {
        let c = db();
        check(
            &c,
            "post exists",
            &post_exists(),
            &["posts_lang_slug"],
            false,
        );
        for n in [1, 3] {
            let sql = langs_with_posts(n);
            assert_eq!(sql.matches('?').count(), n);
            // Only the language list itself (constants) is scanned; posts are searched.
            check_scans(
                &c,
                "langs with posts",
                &sql,
                &[
                    "SEARCH p EXISTS USING COVERING INDEX posts_home (status=? AND kind=? AND lang=?)",
                ],
                false,
                &["CONSTANT ROW", "l", "w"],
            );
        }
    }

    /// `(rows returned, VM steps)` of one statement: the steps follow the index and table
    /// reads, which is what D1 bills as rows read.
    fn work(c: &Connection, sql: &str, args: &[Value]) -> (usize, i32) {
        let mut st = c.prepare(sql).unwrap();
        let n = st
            .query_map(params_from_iter(args.iter()), |_| Ok(()))
            .unwrap()
            .count();
        (n, st.get_status(rusqlite::StatementStatus::VmStep))
    }

    /// `/tag` and `/series` count queries on one language with `n` tagged posts (every post in
    /// one of `n / 20` tags and one of `n / 50` series, so 500 tags at 10,000 posts): the numbers
    /// in ARCHITECTURE's worst-case table. Before the counters (migration 0016) the tag count
    /// grew with the posts: 21,042 steps at 1,000; now it reads the counter index in order,
    /// at most LIMIT rows, whatever the posts.
    #[test]
    fn index_counts_read_at_most_the_page_of_counters() {
        let text = |s: &str| Value::Text(s.into());
        let int = Value::Integer;
        let mut seen = Vec::new();
        for n in [1_000_i64, 10_000, 20_000] {
            let (tags, series) = (n / 20, n / 50);
            let c = db();
            c.execute_batch(&format!(
                "DELETE FROM posts; \
                 INSERT INTO tags (id, slug, name) \
                   WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < {tags}) \
                   SELECT i, 't' || i, 'T' || i FROM k; \
                 INSERT INTO series (id, slug, title) \
                   WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < {series}) \
                   SELECT i, 'r' || i, 'R' || i FROM k; \
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) \
                 INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
                   author_id, title, markdown, html, created_at, updated_at, series_id) \
                 SELECT i, 'post', i, 'en', 's' || i, 'published', i * 1000, 1, 't', 'm', 'h', i, i, \
                   i % {series} + 1 FROM n; \
                 INSERT INTO post_tags (post_id, tag_id) SELECT id, id % {tags} + 1 FROM posts;"
            ))
            .unwrap();
            let (rows, steps) = work(&c, &tag_counts(), &[text("en"), int(500)]);
            let (series_rows, series_steps) = work(&c, &series_counts(), &[text("en"), int(500)]);
            println!(
                "{n} tagged posts: tag counts {rows} rows {steps} steps; series counts {series_rows} rows {series_steps} steps\n{}\n{}",
                plan(&c, &tag_counts()).join("\n"),
                plan(&c, &series_counts()).join("\n")
            );
            let (years, year_steps) = work(&c, &year_counts(0), &[int(0), int(4_000_000_000_000)]);
            println!("{n} posts: year counts {years} rows {year_steps} steps");
            assert!(rows <= 500 && series_rows <= 500, "{rows} {series_rows}");
            // About ten VM steps per row returned (index row, tag by primary key, output).
            assert!(steps < 20 * 500 + 100, "tag counts: {steps} steps");
            assert!(
                series_steps < 20 * 500 + 100,
                "series counts: {series_steps} steps"
            );
            seen.push(steps);
        }
        assert_eq!(
            seen[1], seen[2],
            "10,000 and 20,000 posts both fill the 500-row page"
        );
    }

    /// Worst cases on a 2,000-post site (1,000 per language): VM steps stand in for D1's rows
    /// read. Before the bounds: related 64,010 (every post tagged `notes`), tag counts 21,042,
    /// presence 4,097 (no tags), years 30,646. Tag counts and presence now read counters (see
    /// `index_counts_read_at_most_the_page_of_counters`, `presence_is_one_probe_per_flag`).
    #[test]
    fn big_sites_read_a_bounded_number_of_rows() {
        let int = Value::Integer;
        let text = |s: &str| Value::Text(s.into());
        let c = db();
        c.execute_batch(
            "INSERT INTO tags (id, slug, name) VALUES (1, 'notes', 'Notes'), (2, 'rare', 'Rare'); \
             INSERT INTO post_tags (post_id, tag_id) SELECT id, 1 FROM posts; \
             INSERT INTO post_tags (post_id, tag_id) VALUES (1, 2), (1961, 2);",
        )
        .unwrap();
        let mut args = vec![int(1); RELATED_TAGS + 1];
        args.push(int(3));
        let (rows, steps) = work(&c, &related(), &args);
        println!(
            "related: {rows} rows, {steps} steps\n{}",
            plan(&c, &related()).join("\n")
        );
        assert!(
            steps < 3_000,
            "related reads a bounded number of rows: {steps} steps"
        );
        // Two shared tags first, then the newest of the last-created candidates.
        let mut st = c.prepare(&related()).unwrap();
        let slugs: Vec<String> = st
            .query_map(params_from_iter(args.iter()), |r| r.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        // (Posts older than the last 40 of a tag are not candidates for it: that is the bound.)
        assert_eq!(slugs, ["s1961", "s1999", "s1997"]);

        let (_, steps) = work(&c, &tag_counts(), &[text("en"), int(500)]);
        println!("tag counts: {steps} steps (two counter rows)");
        assert!(steps < 200, "{steps}");

        // No tag anywhere: each flag is one probe of an empty counter range.
        let c = db();
        let (_, steps) = work(&c, &settings_presence(), &[text("en")]);
        println!(
            "presence, 2,000 untagged posts: {steps} steps\n{}",
            plan(&c, &settings_presence()).join("\n")
        );
        assert!(steps < 200, "presence on an untagged site: {steps} steps");
        let (_, steps) = work(&c, &year_counts(0), &[int(0), int(4_000_000_000_000)]);
        println!("year counts: {steps} steps (a covering scan of the published posts)");
    }

    /// The PM's bilingual case: 10,000 `vi` posts, all tagged and in a series, and 10,000 `en`
    /// posts with neither. Presence of `en` used to scan every `post_tags` row (and every
    /// series post) of `vi` before answering "absent": 190,045 VM steps per `en` page miss; then
    /// a window of the 50 newest posts (972 steps, and blind to older tags). Now each flag is
    /// one seek of a counter index: exact, and the same price at any size.
    #[test]
    fn presence_is_one_probe_per_flag() {
        let text = |s: &str| Value::Text(s.into());
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             INSERT INTO tags (id, slug, name) VALUES (1, 't', 'T'); \
             INSERT INTO series (id, slug, title) VALUES (1, 's', 'S'); \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000) \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at, series_id) \
             SELECT i, 'post', i, CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, 's' || i, \
               'published', i * 1000, 1, 't', 'm', 'h', i, i, \
               CASE WHEN i % 2 = 0 THEN 1 END FROM n; \
             INSERT INTO post_tags (post_id, tag_id) SELECT id, 1 FROM posts WHERE lang = 'vi'; \
             INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '\"by_lang\"', 1);",
        )
        .unwrap();
        // The settings read returns the settings rows first; the presence row is `p`.
        let presence = |c: &Connection, lang: &str| {
            let sql = settings_presence();
            let mut st = c.prepare(&sql).unwrap();
            let mut rows = st.query([text(lang)]).unwrap();
            let mut flags = String::new();
            while let Some(r) = rows.next().unwrap() {
                if r.get::<_, String>(0).unwrap() == "p" {
                    flags = r.get::<_, String>(2).unwrap();
                }
            }
            drop(rows);
            (flags, st.get_status(rusqlite::StatementStatus::VmStep))
        };
        for (lang, want) in [("en", "00"), ("vi", "11")] {
            let (got, steps) = presence(&c, lang);
            println!("settings presence {lang}: {got} in {steps} steps");
            assert_eq!(&got[..2], want, "{lang}");
            assert!(steps < 200, "{lang}: {steps} steps");
        }
        // Exact: the oldest `en` post alone gets the tag and the series, behind 9,999 newer
        // `en` posts with neither (the window used to miss it).
        c.execute_batch(
            "INSERT INTO post_tags (post_id, tag_id) VALUES (1, 1); UPDATE posts SET series_id = 1 WHERE id = 1;",
        )
        .unwrap();
        let (got, steps) = presence(&c, "en");
        println!("settings presence en, oldest post tagged: {got} in {steps} steps");
        assert_eq!(&got[..2], "11");
        assert!(steps < 200, "{steps} steps");
        println!("{}", plan(&c, &settings_presence()).join("\n"));
        // One language: the flags follow the main language's listing (every `vi` post here is
        // an original, so it stands for itself): still one seek of a listing index each.
        c.execute_batch("UPDATE settings SET value_json = '\"off\"' WHERE key = 'multilang'")
            .unwrap();
        let (got, steps) = presence(&c, "en");
        println!("settings presence en, off: {got} in {steps} steps");
        assert_eq!(&got[..2], "11");
        assert!(steps < 200, "{steps} steps");
        let all = plan(&c, &settings_presence()).join("\n");
        assert!(
            all.contains("tag_listing_page") && all.contains("listing_series"),
            "{all}"
        );
    }

    #[test]
    fn index_and_related_queries_read_indexes() {
        let c = db();
        c.execute_batch(
            "INSERT INTO tags (id, slug, name) VALUES (1, 't', 'T'); \
             INSERT INTO post_tags (post_id, tag_id) SELECT id, 1 FROM posts WHERE id % 3 = 0;",
        )
        .unwrap();
        check(
            &c,
            "tag counts",
            &tag_counts(),
            &[
                "SEARCH c USING COVERING INDEX listing_counts_tag_native (lang=? AND native>?)",
                "SEARCH t USING INTEGER PRIMARY KEY",
            ],
            false,
        );
        check(
            &c,
            "series counts",
            &series_counts(),
            &[
                "SEARCH c USING COVERING INDEX listing_counts_series_native (lang=? AND native>?)",
                "SEARCH s USING INTEGER PRIMARY KEY",
            ],
            false,
        );
        // The menu's tags: one counter row per id by primary key, each tag by primary key; no
        // scan of any table and no sort.
        for reps in [false, true] {
            check(
                &c,
                "menu tags",
                &menu_tags(3, reps),
                &[
                    "SEARCH t USING INTEGER PRIMARY KEY",
                    "SEARCH c USING PRIMARY KEY (kind=? AND lang=? AND key_id=?)",
                ],
                false,
            );
        }
        check(
            &c,
            "year counts",
            &year_counts(0),
            &["COVERING INDEX posts_by_date"],
            true,
        );
        check_scans(
            &c,
            "index presence",
            &index_presence(2),
            &[
                "CORRELATED SCALAR SUBQUERY",
                "tag_counts_lang (lang=? AND posts>?)",
                "series_counts_lang (lang=? AND posts>?)",
            ],
            true,
            &["CONSTANT ROW", "l"],
        );
        // `c` is the candidate list, at most RELATED_TAGS x RELATED_PER_TAG rows.
        check_scans(&c, "related", &related(), &["post_tags_tag"], true, &["c"]);
        check_scans(
            &c,
            "related reps",
            &related_reps(),
            &["post_tags_tag", "posts_group_lang"],
            true,
            &["c"],
        );
        check_scans(
            &c,
            "settings and presence",
            &settings_presence(),
            &[
                "tag_counts_lang (lang=? AND posts>?)",
                "series_counts_lang (lang=? AND posts>?)",
                "posts_lang_slug",
            ],
            false,
            &["settings", "l", "CONSTANT ROW"],
        );
    }

    /// The taxon queries of a site in one language: one listing probe per tag, series and user
    /// (the tags and users are read whole, as in the per-language form); counts by primary key.
    #[test]
    fn taxon_queries_of_one_language_use_the_listing() {
        let c = db();
        check_scans(
            &c,
            "tag pages reps",
            &tag_pages_reps(),
            &["tag_listing_page"],
            true,
            &["tags"],
        );
        check_scans(
            &c,
            "series pages reps",
            &series_pages_reps(),
            &["listing_series"],
            true,
            &["series"],
        );
        check_scans(
            &c,
            "author pages reps",
            &author_pages_reps(),
            &["listing_author"],
            false,
            &["users"],
        );
        check(
            &c,
            "tag counts reps",
            &tag_counts_reps(),
            &["SEARCH c USING PRIMARY KEY (kind=? AND lang=?)"],
            true,
        );
        check(
            &c,
            "series counts reps",
            &series_counts_reps(),
            &["SEARCH c USING PRIMARY KEY (kind=? AND lang=?)"],
            true,
        );
    }

    /// A site in one language reads its representatives with seeks and ordered walks only: the
    /// slug lookup is one `posts_lang_slug` seek per language (a hop of the same index finds
    /// the next language), a group is probed on `posts_group_lang`, and the feed, sitemap and
    /// llms.txt walk `posts_by_date` in order, so no sort and no scan of `posts`.
    #[test]
    fn representatives_are_found_by_seeks_and_ordered_walks() {
        let c = db();
        let rep = post_rep();
        let lines = plan(&c, &rep);
        println!("post_rep:\n{}", lines.join("\n"));
        check_scans(
            &c,
            "post_rep",
            &rep,
            &[
                "SEARCH p USING INDEX posts_lang_slug (lang=? AND slug=?)",
                "SEARCH o USING INDEX posts_group_lang (translation_group=?)",
                "SEARCH posts USING COVERING INDEX posts_lang_slug (lang>?)",
            ],
            true,
            &["langs"],
        );
        check(
            &c,
            "rep_link",
            REP_LINK,
            &[
                "SEARCH p USING INDEX posts_lang_slug (lang=? AND slug=?)",
                "SEARCH r USING INDEX posts_group_lang (translation_group=?)",
            ],
            true,
        );
        check(
            &c,
            "feed_reps",
            &feed_reps(),
            &["posts_by_date", "posts_group_lang"],
            false,
        );
        let reps = listing_from(ReaderFilter::Reps("en")).unwrap();
        check(
            &c,
            "rows reps",
            &rows(&reps),
            &["posts_by_date", "posts_group_lang"],
            false,
        );
        // The archive of a site in one language: a range of posts_by_date, a group probe per
        // row in another language, and no scan of `posts`.
        let year = listing_from(ReaderFilter::YearReps(2024, "en", Zone::UTC)).unwrap();
        check(
            &c,
            "count year reps",
            &count(&year),
            &["posts_by_date", "posts_group_lang"],
            false,
        );
        check(
            &c,
            "rows year reps",
            &rows(&year),
            &["posts_by_date", "posts_group_lang"],
            false,
        );
        check(
            &c,
            "years reps",
            &years_reps(0),
            &["posts_by_date", "posts_group_lang"],
            true,
        );
        check(
            &c,
            "year counts reps",
            &year_counts_reps(0),
            &["posts_by_date", "posts_group_lang"],
            true,
        );
        // Neighbours: two LIMIT 1 walks that start at the post and stop at a representative.
        check(
            &c,
            "neighbours reps",
            &neighbours_reps(),
            &["posts_by_date", "posts_group_lang"],
            false,
        );
    }

    /// The representative queries return what the rule says, on real SQLite: the fixture's groups
    /// are an `en` and a `vi` row each (a vi row is a translation), so every group is listed
    /// once, by its `en` row.
    #[test]
    fn representative_queries_keep_each_group_once() {
        let c = db();
        let count = |sql: &str, binds: &[Value]| -> usize {
            let mut st = c.prepare(sql).unwrap();
            st.query_map(params_from_iter(binds.iter().cloned()), |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
            .count()
        };
        let en = || Value::Text("en".into());
        // 2,000 rows, a draft every 10th, a page every 50th: 1,800 published, 1,764 posts; the
        // `en` rows (odd i) are 900 groups' worth, none a draft (drafts are even i).
        let feed = count(&feed_reps(), &[en(), en(), Value::Integer(5000)]);
        let en_posts = (1..=2000)
            .filter(|i| i % 2 == 1 && i % 50 != 0 && i % 10 != 0)
            .count();
        assert_eq!(feed, en_posts, "one row per group, in en");
        // The archive counts each group once too: the year counts add up to the same posts.
        let (from, to) = (Value::Integer(i64::MIN), Value::Integer(i64::MAX));
        let mut st = c.prepare(&year_counts_reps(0)).unwrap();
        let total: i64 = st
            .query_map(
                params_from_iter([from.clone(), to.clone(), en(), en()]),
                |r| r.get::<_, i64>(1),
            )
            .unwrap()
            .map(Result::unwrap)
            .sum();
        assert_eq!(total, i64::try_from(en_posts).unwrap(), "one row per group");
        // Every group has an en row here, so the neighbours of one are en rows.
        let side = [en(), en(), Value::Integer(2)];
        let both = [side.clone(), side].concat();
        let mut st = c.prepare(&neighbours_reps()).unwrap();
        let langs: Vec<String> = st
            .query_map(params_from_iter(both), |r| r.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            !langs.is_empty() && langs.iter().all(|l| l == "en"),
            "{langs:?}"
        );
        let link = |slug: &str| -> Option<String> {
            c.query_row(
                REP_LINK,
                [Value::Text("vi".into()), Value::Text(slug.into()), en()],
                |r| r.get(1),
            )
            .ok()
        };
        // vi row 4 (group 2) stands behind en row 3.
        assert_eq!(link("s4").as_deref(), Some("s3"));
        assert_eq!(link("s1"), None, "an en row is not at (vi, slug)");
    }

    #[test]
    fn every_reader_query_uses_the_index_it_is_meant_to() {
        let c = db();
        let year = listing_from(ReaderFilter::Year(2024, Zone::UTC)).unwrap();
        let lang = listing_from(ReaderFilter::Lang("en")).unwrap();

        // Counts read an index alone (home, tag, series and author: see
        // `grouped_listings_read_one_ordered_index_range`).
        check(
            &c,
            "count year",
            &count(&year),
            &["COVERING INDEX posts_by_date"],
            false,
        );
        check(
            &c,
            "count lang",
            &count(&lang),
            &["COVERING INDEX posts_home (status=? AND kind=? AND lang=?)"],
            false,
        );

        // Pages walk the index in order: no sort; each row's cover by the `media` primary key.
        let cover = "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)";
        check(
            &c,
            "rows year",
            &rows(&year),
            &["posts_by_date", cover],
            false,
        );
        check(
            &c,
            "rows lang",
            &rows(&lang),
            &["posts_listing", cover],
            false,
        );

        // The cover and the series are primary-key lookups, not scans of `media` or `series`.
        check(
            &c,
            "post",
            &post(),
            &[
                "posts_lang_slug",
                "SEARCH m USING INTEGER PRIMARY KEY",
                "SEARCH s USING INTEGER PRIMARY KEY",
                "SEARCH u USING INTEGER PRIMARY KEY",
            ],
            false,
        );
        // The D1 engine chose posts_admin (status) here and read every published row; the
        // SQLite bundled for tests does not, so the pin itself is asserted as well.
        assert!(TRANSLATIONS.contains("INDEXED BY posts_group_lang"));
        check(
            &c,
            "translations",
            TRANSLATIONS,
            &["posts_group_lang"],
            false,
        );
        // As above: D1 took `posts_admin` for a plain `p.status` term and read every published
        // row (1030 of 60 in the store contract); the bundled SQLite does not.
        assert!(versions(1).contains("+p.status = 'published'"));
        check(
            &c,
            "versions",
            &versions(3),
            &["posts_group_lang", "SEARCH p USING INTEGER PRIMARY KEY"],
            false,
        );
        check(&c, "neighbours", &neighbours(), &["posts_listing"], false);
        check(
            &c,
            "years",
            &years(0),
            &["COVERING INDEX posts_by_date"],
            true,
        );
        check(&c, "feed", &feed(), &["posts_listing"], false);
        // The sitemap also reads each row's kind (language homes skip pages): same plan.
        assert!(sitemap().contains("p.kind = 'page'"));
        check(&c, "sitemap", &sitemap(), &["posts_by_date"], false);

        // API pages of series: a SEARCH on the slug's unique autoindex, no sort.
        check(
            &c,
            "series page",
            &taxonomy_page("series", "id, slug, title, description"),
            &["SEARCH series USING INDEX sqlite_autoindex_series_1 (slug>?)"],
            false,
        );
    }

    /// Series pages and the per-language tag and series lists (issue #132).
    #[test]
    fn series_and_per_language_queries_use_their_indexes() {
        let c = db();
        // Per-language pages and hreflang sets: one EXISTS per (taxon, language), stopping at
        // the first post. The taxon tables are read whole, like `tags`; the language list is a
        // handful of constant rows.
        for (name, sql, want, scans) in [
            (
                "tag pages",
                tag_pages(3),
                "post_tags_tag",
                &["t", "l", "CONSTANT ROW"][..],
            ),
            (
                "series pages",
                series_pages(3),
                "posts_series (series_id=?)",
                &["s", "l", "CONSTANT ROW"][..],
            ),
        ] {
            check_scans(&c, name, &sql, &[want], true, scans);
        }
        check_scans(
            &c,
            "tag langs",
            &tag_langs(3),
            &["post_tags_tag"],
            true,
            &["l", "CONSTANT ROW"],
        );
        check_scans(
            &c,
            "series langs",
            &series_langs(3),
            &["posts_series (series_id=?)"],
            true,
            &["l", "CONSTANT ROW"],
        );
    }

    /// Author pages (count and page: `grouped_listings_read_one_ordered_index_range`): the
    /// lookup is the unique slug index and the per-language list stops at the first post on
    /// `posts_author_listing`.
    #[test]
    fn author_queries_use_their_indexes() {
        let c = db();
        check(
            &c,
            "author lookup",
            AUTHOR,
            &["sqlite_autoindex_users"],
            false,
        );
        check_scans(
            &c,
            "author pages",
            &author_pages(3),
            &[
                "COVERING INDEX posts_author_listing (author_id=? AND status=? AND kind=? AND lang=?)",
            ],
            true,
            &["u", "l", "CONSTANT ROW"],
        );
        check_scans(
            &c,
            "author langs",
            &author_langs(3),
            &[
                "COVERING INDEX posts_author_listing (author_id=? AND status=? AND kind=? AND lang=?)",
            ],
            true,
            &["l", "CONSTANT ROW"],
        );
    }

    /// The sitemap's tag and series lookups on a large site (10,000 posts, 200 tags with 5 per
    /// post, 50 series (20 used), 3 languages): prints the time of each query (`--nocapture`); no
    /// wall-clock gate (#57), only that every page that should exist is found.
    #[test]
    fn taxon_sitemap_queries_at_ten_thousand_posts() {
        let c = db();
        c.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 8000) \
             INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, \
             author_id, title, markdown, html, created_at, updated_at) \
             SELECT 'post', 100000 + i, CASE i % 3 WHEN 0 THEN 'en' WHEN 1 THEN 'vi' ELSE 'fr' END, \
             'b' || i, 'published', i * 1000, 1, 't', 'm', 'h', i, i FROM n; \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200) \
             INSERT INTO tags (id, slug, name) SELECT i, 't' || i, 'Tag ' || i FROM n; \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 50) \
             INSERT INTO series (id, slug, title) SELECT i, 's' || i, 'Series ' || i FROM n; \
             WITH RECURSIVE k(k) AS (SELECT 0 UNION ALL SELECT k + 1 FROM k WHERE k < 4) \
             INSERT INTO post_tags (post_id, tag_id) SELECT p.id, (p.id + k * 37) % 200 + 1 \
             FROM posts p CROSS JOIN k; \
             UPDATE posts SET series_id = id % 50 + 1, series_position = id WHERE id % 5 < 2;",
        )
        .unwrap();
        let langs = ["en", "vi", "fr"];
        let run = |name: &str, sql: &str, extra: Option<i64>| {
            let mut st = c.prepare(sql).unwrap();
            let mut args: Vec<Value> = langs.iter().map(|l| Value::Text((*l).to_owned())).collect();
            args.extend(extra.map(Value::Integer));
            let t = std::time::Instant::now();
            let n = st
                .query_map(params_from_iter(args), |_| Ok(()))
                .unwrap()
                .count();
            eprintln!("sitemap query {name}: {n} rows in {:?}", t.elapsed());
            n
        };
        assert_eq!(run("tag pages", &tag_pages(3), None), 600);
        assert_eq!(run("series pages", &series_pages(3), None), 60);
        assert_eq!(run("tag langs", &tag_langs(3), Some(1)), 3);
        assert_eq!(run("series langs", &series_langs(3), Some(1)), 3);
    }

    /// Tags by display name: two index searches of `tags_sort_key` merged in order, no sort. The
    /// plan names the index, not how far a page reads: a page deep inside 10,000 rows with the
    /// same key (not yet backfilled) seeks to the cursor's id and reads its own rows plus one,
    /// like the first page, instead of every tie before it.
    #[test]
    fn tags_page_uses_its_index_and_seeks_past_tied_keys() {
        let c = db();
        // On an empty schema, like a fresh D1.
        check(
            &c,
            "tags page",
            &tags_by_name("id, slug, name"),
            &[
                "SEARCH tags USING INDEX tags_sort_key (sort_key=? AND id>?)",
                "SEARCH tags USING INDEX tags_sort_key (sort_key>?)",
                "MERGE (UNION ALL)",
            ],
            false,
        );
        c.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10000) \
             INSERT INTO tags (id, slug, name, sort_key) \
             SELECT i, 't' || i, 'T', CASE WHEN i <= 9000 THEN '' ELSE 'k' || (i % 7) END FROM n;",
        )
        .unwrap();
        let page = |key: &str, id: i64| {
            let mut st = c.prepare(&tags_by_name("id, slug, name")).unwrap();
            let args = [
                Value::Text(key.to_owned()),
                Value::Integer(id),
                Value::Text(key.to_owned()),
                Value::Integer(101),
            ];
            let ids: Vec<i64> = st
                .query_map(params_from_iter(args), |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            (ids, st.get_status(rusqlite::StatementStatus::VmStep))
        };
        let (first, first_steps) = page("", 0);
        assert_eq!(first, (1..=101).collect::<Vec<_>>());
        let (deep, deep_steps) = page("", 5000);
        assert_eq!(deep, (5001..=5101).collect::<Vec<_>>());
        assert!(
            deep_steps <= first_steps + 50,
            "deep page {deep_steps} VM steps, first page {first_steps}"
        );
        // Crossing from the tied '' rows into keyed ones, and within a keyed run.
        let (edge, _) = page("", 8950);
        assert_eq!(edge.len(), 101);
        assert_eq!(edge[..50], (8951..=9000).collect::<Vec<_>>()[..]);
        let (k0, _) = page("k0", 9100);
        assert!(k0.iter().take_while(|&&i| i % 7 == 0).all(|&i| i > 9100));
        assert_eq!(k0[0], 9107);
    }

    /// The admin lists with a post count: the count is a counter-row probe by primary key per
    /// tag or series; `posts`, `post_tags` and `posts_series` are never read. The by-posts sort
    /// reads every tag or series once (by design) and sorts it.
    #[test]
    fn counted_lists_read_only_counter_rows() {
        let c = db();
        let tag_cols = "id, slug, name";
        let ser_cols = "id, slug, title, description";
        let tag_probe = "SEARCH c USING PRIMARY KEY (tag_id=?)";
        let ser_probe = "SEARCH c USING PRIMARY KEY (series_id=?)";
        let tag_name = tags_by_name(&tag_cols_counted(tag_cols));
        check(
            &c,
            "tags by name, counted",
            &tag_name,
            &[
                "SEARCH tags USING INDEX tags_sort_key (sort_key=? AND id>?)",
                "SEARCH tags USING INDEX tags_sort_key (sort_key>?)",
                tag_probe,
            ],
            false,
        );
        check(
            &c,
            "series by slug, counted",
            &taxonomy_page("series", &series_cols_counted(ser_cols)),
            &[
                "SEARCH series USING INDEX sqlite_autoindex_series_1 (slug>?)",
                ser_probe,
            ],
            false,
        );
        for (name, sql, probe, table) in [
            ("tags by posts", tags_by_posts(tag_cols), tag_probe, "tags"),
            (
                "series by posts",
                series_by_posts(ser_cols),
                ser_probe,
                "series",
            ),
        ] {
            check_scans(&c, name, &sql, &[probe], true, &[table]);
            let all = plan(&c, &sql).join("\n");
            for t in ["posts", "post_tags", "posts_series"] {
                assert!(
                    !all.contains(&format!(" {t} ")) && !all.ends_with(&format!(" {t}")),
                    "{name}: reads {t}:\n{all}"
                );
            }
        }
    }

    /// The export listings: a primary-key range read in key order, nothing else.
    #[test]
    fn export_listings_are_primary_key_ranges() {
        let c = db();
        for (name, sql, table) in [
            ("comments by id", comments_by_id(), "comments"),
            ("users by id", users_by_id(), "users"),
        ] {
            check(&c, name, &sql, &[], false);
            assert_eq!(
                plan(&c, &sql),
                [format!(
                    "SEARCH {table} USING INTEGER PRIMARY KEY (rowid>?)"
                )],
                "{name}"
            );
        }
    }

    /// The admin's status counts and top tags (`post_counts`, `top_tags`).
    #[test]
    fn admin_counts_use_the_index_they_are_meant_to() {
        let c = db();
        // The admin's status counts: capped ranges of one index, no table read, no sort.
        for (kind, lang) in [(false, false), (true, false), (false, true), (true, true)] {
            let sql = post_counts(kind, lang, false);
            check_scans(
                &c,
                &format!("post counts kind={kind} lang={lang}"),
                &sql,
                &["COVERING INDEX posts_listing (status=? AND kind=?"],
                false,
                &["CONSTANT ROW"],
            );
            assert!(
                !plan(&c, &sql)
                    .iter()
                    .any(|l| l.contains("SEARCH posts USING INDEX"))
            );
        }
        // The sidebar's top tags: the newest links by primary key, each candidate by
        // `post_tags_tag`, posts and tags by primary key; sorts only the window's few rows.
        check_scans(
            &c,
            "top tags",
            &top_tags(),
            &[
                "post_tags_tag (tag_id=?)",
                "SEARCH wp USING INTEGER PRIMARY KEY",
                "SEARCH t USING INTEGER PRIMARY KEY",
                "SEARCH p USING INTEGER PRIMARY KEY",
            ],
            true,
            &["post_tags", "w", "l", "h", "b", "c LEFT-JOIN"],
        );
    }

    /// A site of `n` posts spread over the four statuses, each with three of 30 tags.
    fn site(n: u32) -> Connection {
        let c = db();
        c.execute_batch(&format!(
            "DELETE FROM posts; \
             WITH RECURSIVE t(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM t WHERE i < 30) \
             INSERT INTO tags (id, slug, name) SELECT i, 't' || i, 'T' || i FROM t; \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, trashed_from, \
             published_at, author_id, title, markdown, html, created_at, updated_at) \
             SELECT i, 'post', i, 'en', 'x' || i, \
             CASE i % 4 WHEN 0 THEN 'draft' WHEN 1 THEN 'scheduled' WHEN 2 THEN 'published' \
             ELSE 'trashed' END, CASE i % 4 WHEN 3 THEN 'draft' END, \
             CASE WHEN i % 4 IN (1, 2) THEN i END, 1, 't', 'm', 'h', i, i FROM n; \
             INSERT OR IGNORE INTO post_tags (post_id, tag_id) \
             SELECT id, id % 30 + 1 FROM posts UNION ALL SELECT id, id * 7 % 30 + 1 FROM posts \
             UNION ALL SELECT id, id * 13 % 30 + 1 FROM posts;"
        ))
        .unwrap();
        c
    }

    /// SQLite's VM steps for one run of `sql`: they grow with every row a statement visits,
    /// so equal steps on a site ten times larger means the reads do not grow with the site.
    fn steps(c: &Connection, sql: &str) -> i32 {
        let mut st = c.prepare(sql).unwrap();
        let n = st.parameter_count();
        let args = std::iter::repeat_n(Value::Text("post".into()), n);
        let mut rows = st.query(params_from_iter(args)).unwrap();
        while rows.next().unwrap().is_some() {}
        drop(rows);
        st.get_status(rusqlite::StatementStatus::VmStep)
    }

    /// The admin's counts and top tags read a bounded number of rows: 4,000 posts or
    /// 40,000, the same work (every status and tag is past its cap in both). The grouped
    /// count they replace grows with the site, which shows the measure sees a scan.
    #[test]
    fn admin_counts_do_not_grow_with_the_site() {
        let small = site(4_000);
        let large = site(40_000);
        for sql in [
            post_counts(true, false, false),
            post_counts(false, false, false),
            // The admin list's group counts: the same capped ranges plus one sibling probe
            // (`posts_group_lang`, one entry per language) for each entry counted.
            post_counts(true, false, true),
            post_counts(false, false, true),
            top_tags(),
        ] {
            let (a, b) = (steps(&small, &sql), steps(&large, &sql));
            println!("steps {a} / {b}: {}", &sql[..sql.len().min(60)]);
            // (a probe's step count wobbles by one with the rowid it lands on)
            assert!(
                (a - b).abs() <= 2,
                "steps grew with the site ({a} -> {b}):\n{sql}"
            );
        }
        let old = "SELECT status, COUNT(*) FROM posts INDEXED BY posts_listing \
                   WHERE kind = ? GROUP BY status";
        assert!(steps(&large, old) > 5 * steps(&small, old));
    }

    /// The capped answers themselves: each status stops at `COUNT_CAP`, each tag at
    /// `TAG_COUNT_CAP` + 1 links, of which only kind `post`, not trashed, count as posts.
    #[test]
    fn admin_counts_stop_at_their_caps() {
        let c = site(40_000);
        let row: Vec<i64> = c
            .query_row(
                &post_counts(true, false, false),
                ["post", "post", "post", "post"],
                |r| (0..4).map(|i| r.get(i)).collect(),
            )
            .unwrap();
        assert_eq!(row, [COUNT_CAP; 4]);
        let mut st = c.prepare(&top_tags()).unwrap();
        let rows: Vec<(i64, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(5)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows.len(), TOP_TAG_CANDIDATES);
        for (total, packed) in rows {
            assert_eq!(total, i64::try_from(TOP_TAGS).unwrap() + 1);
            assert_eq!(
                packed / PACK,
                TAG_COUNT_CAP + 1,
                "links read stop at the cap + 1"
            );
            // Trashed posts are read but not counted.
            assert!(
                (1..=TAG_COUNT_CAP + 1).contains(&(packed % PACK)),
                "{packed}"
            );
        }
    }

    /// 1,000 published posts: 400 vi+en groups (the first id alternates between the two),
    /// 100 vi-only and 100 en-only; every post tagged 1, by author 1, 30% in series 1, a few
    /// pinned, dates interleaved, and every post found by the search word `common`.
    const BILINGUAL_SEED: &str = "DELETE FROM posts; \
             INSERT INTO settings (key, value_json, updated_at) \
               VALUES ('site_languages', '[\"vi\"]', 0); \
             INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '\"by_lang\"', 0) \
               ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json; \
             INSERT INTO tags (id, slug, name) VALUES (1, 't', 'T'); \
             INSERT INTO series (id, slug, title) VALUES (1, 'r', 'R'); \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 500) \
             INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at) \
             SELECT i, 'media/' || i || '/c.jpg', 'image/jpeg', 1, 1200, 800, 0 FROM n; \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000) \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at, pinned, series_id, \
               series_position, cover_media_id) \
             SELECT i, 'post', CASE WHEN i <= 800 THEN (i + 1) / 2 * 2 - 1 ELSE i END, \
               CASE WHEN i > 900 THEN 'en' WHEN i > 800 THEN 'vi' \
                 WHEN (i % 2 = 1) = (((i + 1) / 2) % 2 = 0) THEN 'en' ELSE 'vi' END, \
               's' || i, 'published', (i * 37 % 1000) * 1000 + i, 1, 't', 'm', 'h', i, i, \
               i % 97 = 0, CASE WHEN i % 10 < 3 THEN 1 END, i, \
               CASE WHEN i % 2 = 1 THEN (i + 1) / 2 END FROM n; \
             INSERT INTO post_tags (post_id, tag_id) SELECT id, 1 FROM posts; \
             INSERT INTO posts_fts (rowid, title, body) SELECT id, 'walrus', 'common' FROM posts;";

    fn bilingual_site() -> Connection {
        let c = db();
        c.execute_batch(BILINGUAL_SEED).unwrap();
        c
    }

    /// One listing page (count, then rows) on `c`: (count, rows listed, count steps, rows steps).
    fn listing_page(c: &Connection, f: ReaderFilter<'_>, offset: i64) -> (i64, Vec<i64>, i32, i32) {
        let text = |s: &str| Value::Text(s.into());
        let (lang, key) = match f {
            ReaderFilter::Home(l) | ReaderFilter::NativeHome(l) => (l, None),
            ReaderFilter::Tag(TagId(k), l)
            | ReaderFilter::Series(SeriesId(k), l)
            | ReaderFilter::Author(plumblog_model::UserId(k), l)
            | ReaderFilter::NativeTag(TagId(k), l)
            | ReaderFilter::NativeSeries(SeriesId(k), l)
            | ReaderFilter::NativeAuthor(plumblog_model::UserId(k), l) => (l, Some(k)),
            ReaderFilter::Lang(_)
            | ReaderFilter::NativeYear(..)
            | ReaderFilter::Year(..)
            | ReaderFilter::Reps(_)
            | ReaderFilter::YearReps(..) => {
                unreachable!("not a grouped listing")
            }
        };
        let g = grouped(f).unwrap();
        let mut st = c.prepare(GROUPED_COUNT).unwrap();
        let total: i64 = st
            .query_row(
                params_from_iter([text(g.kind), text(lang), Value::Integer(key.unwrap_or(0))]),
                |r| r.get(0),
            )
            .unwrap();
        let count_steps = st.get_status(rusqlite::StatementStatus::VmStep);
        let mut args = vec![text(lang)];
        args.extend(key.map(Value::Integer));
        args.extend([Value::Integer(10), Value::Integer(offset)]);
        let mut st = c.prepare(&g.rows).unwrap();
        let ids: Vec<i64> = st
            .query_map(params_from_iter(args.iter()), |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let rows_steps = st.get_status(rusqlite::StatementStatus::VmStep);
        (total, ids, count_steps, rows_steps)
    }

    /// Listings that show each translation group once, on `bilingual_site` (600 groups):
    /// the steps of each page (count + rows), printed (`--nocapture`), against a bound just
    /// above the measured value: home 1,119 (p1) and 1,239 (p5), tag 1,111, series 1,127, author
    /// 1,111 (909, 1,029, 901, 917 and 901 before 0042's ordered tag read, about 21 a row; half
    /// the posts with a cover, read with the row: 763, 883, 755, 765 and 755 without), search
    /// 23,806 (23,032 before 0042), `/tag` and `/series` index 21 and 22. The same pages listing one
    /// language only (before) cost: home 2,265 and 2,385, tag 24,346, series 3,974, author
    /// 2,259, search 13,753. D1's own rows read: selftest
    /// `d1_grouped_listings_read_a_bounded_number_of_rows`.
    #[test]
    fn grouped_listings_read_a_bounded_number_of_rows() {
        let c = bilingual_site();
        let cases = [
            ("home en p1", ReaderFilter::Home("en"), 0, 1_150),
            ("home en p5", ReaderFilter::Home("en"), 40, 1_270),
            ("home vi p1", ReaderFilter::Home("vi"), 0, 1_150),
            ("tag en p1", ReaderFilter::Tag(TagId(1), "en"), 0, 1_150),
            (
                "series en p1",
                ReaderFilter::Series(SeriesId(1), "en"),
                0,
                1_150,
            ),
            (
                "author en p1",
                ReaderFilter::Author(plumblog_model::UserId(1), "en"),
                0,
                1_150,
            ),
        ];
        for (name, f, offset, most) in cases {
            let (total, ids, cs, rs) = listing_page(&c, f, offset);
            println!(
                "{name}: count {cs} + rows {rs} = {} steps ({total} groups, {} rows)",
                cs + rs,
                ids.len()
            );
            assert_eq!(ids.len(), 10, "{name}");
            assert!(cs + rs < most, "{name}: {} steps", cs + rs);
        }
        let text = |s: &str| Value::Text(s.into());
        let mut args = vec![text("\"common\"*")];
        args.extend(std::iter::repeat_n(text("en"), SEARCH_LANG_BINDS));
        args.push(Value::Integer(21));
        let (n, steps) = work(&c, &search(), &args);
        println!("search en: {steps} steps ({n} rows)");
        assert_eq!(n, 21);
        // (23,806 before the hit cap: the capped MATCH is a materialised subquery, a few steps a hit.)
        assert!(steps < 30_000, "search: {steps} steps");
        for (name, sql) in [
            ("tag index", tag_counts()),
            ("series index", series_counts()),
        ] {
            let (n, steps) = work(&c, &sql, &[text("en"), Value::Integer(500)]);
            println!("{name} en: {steps} steps ({n} rows)");
            assert_eq!(n, 1, "{name}");
            assert!(steps < 40, "{name}: {steps} steps");
        }
    }

    /// List covers at scale (`--nocapture` prints it): the steps of one page's rows
    /// at 1.7k, 8.5k and 15k published posts (`BILINGUAL_SEED`'s shape, every odd post with a
    /// cover), without the cover join (before) and with it. The join is one `media` primary-key
    /// read per row with a cover, so the difference is per page, not per site: it must not grow
    /// with the posts. ARCHITECTURE's rows-read table quotes this output.
    #[test]
    fn list_covers_cost_per_page_not_per_site() {
        let before = |sql: &str| {
            sql.replace(&format!(", {COVER_COLS}"), "")
                .replace("LEFT JOIN media m ON m.id = p.cover_media_id ", "")
        };
        let text = |s: &str| Value::Text(s.into());
        let int = Value::Integer;
        let mut added = Vec::new();
        for n in [1_700_i64, 8_500, 15_000] {
            let c = db();
            let (both, vi) = (n * 8 / 10, n * 9 / 10);
            c.execute_batch(&format!(
                "DELETE FROM posts; \
                 INSERT INTO settings (key, value_json, updated_at) \
                   VALUES ('site_languages', '[\"vi\"]', 0); \
                 INSERT INTO tags (id, slug, name) VALUES (1, 't', 'T'); \
                 INSERT INTO series (id, slug, title) VALUES (1, 'r', 'R'); \
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {half}) \
                 INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at) \
                 SELECT i, 'media/' || i || '/c.jpg', 'image/jpeg', 1, 1200, 800, 0 FROM n; \
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) \
                 INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
                   author_id, title, markdown, html, created_at, updated_at, pinned, series_id, \
                   series_position, cover_media_id) \
                 SELECT i, 'post', CASE WHEN i <= {both} THEN (i + 1) / 2 * 2 - 1 ELSE i END, \
                   CASE WHEN i > {vi} THEN 'en' WHEN i > {both} THEN 'vi' \
                     WHEN (i % 2 = 1) = (((i + 1) / 2) % 2 = 0) THEN 'en' ELSE 'vi' END, \
                   's' || i, 'published', (i * 37 % {n}) * 1000 + i, 1, 't', 'm', 'h', i, i, \
                   i % 97 = 0, CASE WHEN i % 10 < 3 THEN 1 END, i, \
                   CASE WHEN i % 2 = 1 THEN (i + 1) / 2 END FROM n; \
                 INSERT INTO post_tags (post_id, tag_id) SELECT id, 1 FROM posts;",
                half = n / 2
            ))
            .unwrap();
            let grouped_args = |key: Option<i64>, offset: i64| {
                let mut a = vec![text("en")];
                a.extend(key.map(int));
                a.extend([int(10), int(offset)]);
                a
            };
            let year = listing_from(ReaderFilter::Year(1970, Zone::UTC)).unwrap();
            let (from, to) = year_bounds(1970).unwrap();
            let cases = [
                (
                    "home p1",
                    grouped(ReaderFilter::Home("en")).unwrap().rows,
                    grouped_args(None, 0),
                ),
                (
                    "home p5",
                    grouped(ReaderFilter::Home("en")).unwrap().rows,
                    grouped_args(None, 40),
                ),
                (
                    "tag p1",
                    grouped(ReaderFilter::Tag(TagId(1), "en")).unwrap().rows,
                    grouped_args(Some(1), 0),
                ),
                (
                    "series p1",
                    grouped(ReaderFilter::Series(SeriesId(1), "en"))
                        .unwrap()
                        .rows,
                    grouped_args(Some(1), 0),
                ),
                (
                    "author p1",
                    grouped(ReaderFilter::Author(plumblog_model::UserId(1), "en"))
                        .unwrap()
                        .rows,
                    grouped_args(Some(1), 0),
                ),
                (
                    "year p1",
                    rows(&year),
                    vec![int(from), int(to), int(10), int(0)],
                ),
            ];
            for (name, sql, args) in cases {
                // A reformatted query would make `before` a no-op and the test pass on nothing.
                assert_ne!(before(&sql), sql, "{name}: the cover join was not stripped");
                let (rows_before, was) = work(&c, &before(&sql), &args);
                let (rows_after, now) = work(&c, &sql, &args);
                assert_eq!((rows_before, rows_after), (10, 10), "{n} {name}");
                println!("{n} posts, {name}: {was} -> {now} steps (+{})", now - was);
                added.push((name, n, now - was));
            }
        }
        for (name, n, extra) in &added {
            let at_small = added
                .iter()
                .find(|(m, k, _)| m == name && *k == 1_700)
                .unwrap()
                .2;
            assert!(
                *extra <= 200 && *extra <= at_small + 20,
                "{name} at {n}: +{extra} steps"
            );
        }
    }
}
