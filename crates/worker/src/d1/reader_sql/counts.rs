//! The counter-row reads of the reader's tag, series and archive pages.

use super::{LISTED, represents};

/// Tags of one language's `/tag` page (`by_lang`), with counts: the language's tag counter rows
/// (`listing_counts_tag_native`, migration 0025, which holds only rows with `native > 0`, i.e.
/// a tag page that is no 404) in index order, most posts written in the language first, then
/// the older tag, each joined to its tag by primary key. The count is the tag page's own total.
/// Reads at most `LIMIT` rows of each.
pub(in crate::d1) fn tag_counts() -> String {
    "SELECT t.slug, t.name, c.native FROM listing_counts c INDEXED BY listing_counts_tag_native \
     CROSS JOIN tags t ON t.id = c.key_id WHERE c.kind = 'tag' AND c.native > 0 AND c.lang = ? \
     ORDER BY c.native DESC, c.key_id LIMIT ?"
        .to_owned()
}

/// [`tag_counts`] for a site in one language: every tag with an entry in the main language's
/// listing, not only those with a post written in it. The partial index holds just the latter,
/// so this reads the language's counter rows by primary key and sorts them: a few rows per tag,
/// never per post.
pub(in crate::d1) fn tag_counts_reps() -> String {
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
pub(in crate::d1) fn menu_tags(n: usize, reps: bool) -> String {
    let col = if reps { "entries" } else { "native" };
    let marks = vec!["?"; n].join(", ");
    format!(
        "SELECT t.id, t.slug, t.name FROM tags t CROSS JOIN listing_counts c \
         ON c.kind = 'tag' AND c.lang = ? AND c.key_id = t.id \
         WHERE t.id IN ({marks}) AND c.{col} > 0"
    )
}

/// As [`tag_counts_reps`] for series.
pub(in crate::d1) fn series_counts_reps() -> String {
    "SELECT s.slug, s.title, s.description, c.entries FROM listing_counts c \
     CROSS JOIN series s ON s.id = c.key_id \
     WHERE c.kind = 'series' AND c.lang = ? AND c.entries > 0 \
     ORDER BY c.entries DESC, c.key_id LIMIT ?"
        .to_owned()
}

/// As [`tag_counts`] for series (`listing_counts_series_native`), joined through the `series`
/// primary key.
pub(in crate::d1) fn series_counts() -> String {
    "SELECT s.slug, s.title, s.description, c.native FROM listing_counts c \
     INDEXED BY listing_counts_series_native CROSS JOIN series s ON s.id = c.key_id \
     WHERE c.kind = 'series' AND c.native > 0 AND c.lang = ? \
     ORDER BY c.native DESC, c.key_id LIMIT ?"
        .to_owned()
}

/// [`years`] with the post count of each year.
pub(in crate::d1) fn year_counts(offset: i32) -> String {
    format!(
        "SELECT CAST(strftime('%Y', p.published_at / 1000.0 + {offset}, 'unixepoch') AS INTEGER) AS y, \
         COUNT(*) FROM posts p WHERE {LISTED} AND p.published_at >= ? AND p.published_at < ? \
         GROUP BY y ORDER BY y DESC"
    )
}

/// [`year_counts`] counting the posts that represent their group for the main language.
/// Binds the range, then the language twice.
pub(in crate::d1) fn year_counts_reps(offset: i32) -> String {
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
pub(in crate::d1) fn year_counts_native(offset: i32) -> String {
    format!(
        "SELECT CAST(strftime('%Y', p.published_at / 1000.0 + {offset}, 'unixepoch') AS INTEGER) AS y, \
         COUNT(*) FROM posts p INDEXED BY posts_listing WHERE {LISTED} AND p.lang = ? \
         AND p.published_at >= ? AND p.published_at < ? GROUP BY y ORDER BY y DESC"
    )
}
