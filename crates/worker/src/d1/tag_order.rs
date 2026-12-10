//! A post's tags in its order (migration 0042): the first is its primary section. Every read
//! orders by `(position, tag_id)`: a Worker from before 0042 still writes position 0 while a
//! deploy runs, and the tie-break keeps one stable order for those links. Each aggregate reads
//! an ordered subquery (SQLite never flattens an ordered subquery into an aggregate, so rows
//! reach it in order) on `post_tags_order`, with no sort.

use plumblog_model::TagId;

/// `ids` as a JSON array (numbers we format, never user text): one parameter for `json_each`.
pub(super) fn ids_json(ids: &[TagId]) -> String {
    let list: Vec<String> = ids.iter().map(|t| t.0.to_string()).collect();
    format!("[{}]", list.join(","))
}

/// The tag ids of post `p` as one text column, `"3,1,2"` in the post's order.
macro_rules! tag_ids_col {
    () => {
        "(SELECT group_concat(tag_id) FROM (SELECT tag_id FROM post_tags \
         WHERE post_id = p.id ORDER BY position, tag_id))"
    };
}
pub(super) use tag_ids_col;

/// The tags of post `p` as JSON `[[id, slug, name], ...]` in the post's order: names may hold
/// any character, so no separator-joined list. CROSS JOIN keeps `post_tags` the outer loop.
pub(super) const READER_TAGS_COL: &str = "(SELECT json_group_array(json_array(id, slug, name)) \
     FROM (SELECT t.id, t.slug, t.name FROM post_tags pt CROSS JOIN tags t ON t.id = pt.tag_id \
     WHERE pt.post_id = p.id ORDER BY pt.position, pt.tag_id))";

/// The tags of post `p` as JSON `[{"id", "name"}, ...]` in the post's order (the editor's chips).
pub(super) const TAG_NAMES_COL: &str = "(SELECT json_group_array(json_object('id', id, 'name', name)) \
     FROM (SELECT t.id, t.name FROM post_tags pt CROSS JOIN tags t ON t.id = pt.tag_id \
     WHERE pt.post_id = p.id ORDER BY pt.position, pt.tag_id))";

/// Inserts the links of post `{id}` from a JSON array of tag ids (`?`, no duplicates), each at
/// its 1-based place in the array. A link the post keeps only moves: `position` alone changes,
/// which fires the content version trigger and none of the count or listing ones.
pub(super) fn save_tags_sql(id_sql: &str) -> String {
    format!(
        "INSERT INTO post_tags (post_id, tag_id, position) \
         SELECT {id_sql}, value, key + 1 FROM json_each(?) WHERE true \
         ON CONFLICT (post_id, tag_id) DO UPDATE SET position = excluded.position \
         WHERE position != excluded.position"
    )
}

/// Merging tag `?1` into `?2`: a post without `?2` gets it at `?1`'s place; a post with both
/// keeps its one link to `?2` where it was. The FK cascade then removes `?1`'s links.
pub(super) const MERGE_LINKS_SQL: &str = "INSERT OR IGNORE INTO post_tags (post_id, tag_id, position) \
     SELECT post_id, ?2, position FROM post_tags WHERE tag_id = ?1";
