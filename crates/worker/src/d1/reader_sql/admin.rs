//! The admin list and export reads: taxonomy pages, counted columns, id-ordered dumps.

use super::super::users::USER_COLS;

/// A page of series by slug: `slug > ?` then `LIMIT ?` walk the slug's unique
/// autoindex in order, with no sort and no scan. The first page binds `''`, which sorts
/// before every slug (a slug is never empty).
pub(in crate::d1) fn taxonomy_page(table: &str, cols: &str) -> String {
    format!("SELECT {cols} FROM {table} WHERE slug > ? ORDER BY slug LIMIT ?")
}

/// A page of tags in display-name order after a cursor `(sort_key, id)`, binds
/// `key, id, key, limit`: the rest of the cursor's key by id, then the later keys, merged in
/// `(sort_key, id)` order. Two index ranges of `tags_sort_key` (migration 0015), no sort. A row
/// value `(sort_key, id) > (?, ?)` would seek on the key only and step through every row that
/// ties with it (all not-yet-backfilled rows share `''`). `cols`, then `sort_key` last (the
/// next cursor).
pub(in crate::d1) fn tags_by_name(cols: &str) -> String {
    format!(
        "SELECT {cols}, sort_key FROM tags WHERE sort_key = ? AND id > ? \
         UNION ALL SELECT {cols}, sort_key FROM tags WHERE sort_key > ? \
         ORDER BY sort_key, id LIMIT ?"
    )
}

/// Published listed posts of a tag or series, summed over languages, read from the counter
/// rows (migration 0016) by their primary key; no row means 0. Never touches posts or links.
pub(in crate::d1) fn counted(table: &str, key: &str, outer: &str) -> String {
    format!("COALESCE((SELECT SUM(posts) FROM {table} c WHERE c.{key} = {outer}.id), 0)")
}

/// The tag columns of an admin list plus the post count (right after them).
pub(in crate::d1) fn tag_cols_counted(cols: &str) -> String {
    format!("{cols}, {}", counted("tag_counts", "tag_id", "tags"))
}

/// The series columns of an admin list plus the post count (last column).
pub(in crate::d1) fn series_cols_counted(cols: &str) -> String {
    format!(
        "{cols}, {}",
        counted("series_counts", "series_id", "series")
    )
}

/// Tags most used first, then display-name order, `LIMIT ? OFFSET ?`. Reads every tag and its
/// counter rows (tags x languages), sorts them, and returns the page: bounded by the number of
/// tags, never by posts. `cols`: the tag columns; the count follows them.
pub(in crate::d1) fn tags_by_posts(cols: &str) -> String {
    format!(
        "SELECT {} AS n FROM tags ORDER BY n DESC, sort_key, id LIMIT ? OFFSET ?",
        tag_cols_counted(cols)
    )
}

/// As [`tags_by_posts`] for series; ties by slug.
pub(in crate::d1) fn series_by_posts(cols: &str) -> String {
    format!(
        "SELECT {} AS n FROM series ORDER BY n DESC, slug LIMIT ? OFFSET ?",
        series_cols_counted(cols)
    )
}

/// Every user by id after a cursor id (0 = from the start): a range of the primary key.
pub(in crate::d1) fn users_by_id() -> String {
    format!("SELECT {USER_COLS} FROM users WHERE id > ? ORDER BY id LIMIT ?")
}
