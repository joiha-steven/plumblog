//! The owner-notice read (comments phase C5), in a file the host tests compile too (`d1.rs` is
//! wasm-only), so a plan test reads the very text D1 runs.

/// Pending comments with an id above `?1`, lowest id first, at most `?2`, each with its post, and
/// (last column) how many comments wait in all, counted up to the cap `?3`. `INDEXED BY` the
/// partial `comments_pending_id` index: both reads touch only pending rows, however many
/// approved comments there are. The count has no correlation, so SQLite runs it once.
pub(crate) const PENDING_AFTER_SQL: &str = "SELECT c.id, c.post_id, c.parent_id, c.author_name, c.body, c.body_html, c.status, \
     c.created_at, c.commenter_id, c.author_user_id, c.reply_to_id, c.edited_at, c.edit_locked, \
     p.lang, p.slug, p.title, p.status, \
     (SELECT COUNT(*) FROM (SELECT 1 FROM comments INDEXED BY comments_pending_id \
      WHERE status = 'pending' LIMIT ?3)) \
     FROM comments c INDEXED BY comments_pending_id JOIN posts p ON p.id = c.post_id \
     WHERE c.status = 'pending' AND c.id > ?1 ORDER BY c.id LIMIT ?2";

/// The highest pending id (NULL when none): the partial index's last entry, one row read.
pub(crate) const NEWEST_PENDING_SQL: &str =
    "SELECT MAX(id) FROM comments INDEXED BY comments_pending_id WHERE status = 'pending'";
