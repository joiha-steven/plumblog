//! The threads view's two statements, in a file the host tests compile too, so a plan test
//! reads the very text D1 runs (`d1.rs` is wasm-only).

/// A comment of the status that is the first of its thread to hold it, in queue order: the
/// threads view's page. Third column is the thread's root. A root is always first (its replies
/// are newer); a reply is first when its root does not hold the status and no older sibling does:
/// a primary-key seek and a `comments_parent` seek (forced: left alone the planner reads every
/// older comment of the status for each row, quadratic on a spam flood).
pub(crate) const THREAD_FIRSTS_SQL: &str = "SELECT c.created_at, c.id, COALESCE(c.parent_id, c.id) \
     FROM comments c WHERE c.status = ?1 AND (?2 IS NULL OR (c.created_at, c.id) > (?2, ?3)) \
     AND (c.parent_id IS NULL OR (\
       NOT EXISTS (SELECT 1 FROM comments r WHERE r.id = c.parent_id AND r.status = ?1) \
       AND NOT EXISTS (SELECT 1 FROM comments e INDEXED BY comments_parent \
         WHERE e.parent_id = c.parent_id AND e.status = ?1 \
           AND (e.created_at, e.id) < (c.created_at, c.id)))) \
     ORDER BY c.created_at, c.id LIMIT ?4";

/// Every comment of the threads whose root ids are the JSON array `?1`, `rn` counting each
/// thread's comments oldest first (the caller drops what is past the cap). `?2` is the most rows
/// of one thread to read: the root, `THREAD_REPLIES_MAX` replies and one more to tell "cut" from
/// "exactly full".
pub(crate) const THREAD_COMMENTS_SQL: &str = "SELECT c.id, c.post_id, c.parent_id, c.author_name, c.body, \
     c.body_html, c.status, c.created_at, c.commenter_id, c.author_user_id, c.reply_to_id, \
     c.edited_at, c.edit_locked, p.lang, p.slug, p.title, p.status, c.rn \
     FROM (SELECT t.*, ROW_NUMBER() OVER (PARTITION BY COALESCE(t.parent_id, t.id) \
             ORDER BY t.created_at, t.id) AS rn \
           FROM (SELECT * FROM comments WHERE id IN (SELECT value FROM json_each(?1)) \
                 UNION ALL \
                 SELECT * FROM comments WHERE parent_id IN (SELECT value FROM json_each(?1))) t) c \
     JOIN posts p ON p.id = c.post_id WHERE c.rn <= ?2 ORDER BY c.created_at, c.id";
