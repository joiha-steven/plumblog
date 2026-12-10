//! The two statements of a trust or block press, in a file the host tests compile too (`d1.rs`
//! is wasm-only), so a plan test reads the very text D1 runs.

/// How many of one browser's comments wait, counted up to `?2` (the cap plus one). The partial
/// `comments_commenter` index finds that browser's rows (forced: left alone the planner may walk
/// `comments_status`, every pending comment of the site, for each press).
pub(crate) const COUNT_PENDING_OF_SQL: &str = "SELECT COUNT(*) FROM (SELECT 1 FROM comments INDEXED BY comments_commenter \
     WHERE commenter_id = ?1 AND status = 'pending' LIMIT ?2)";

/// Moves at most `?3` of one browser's PENDING comments to `?1`, oldest first, by primary key:
/// no row of another browser or another status is touched. Approving locks the edit window.
/// `RETURNING` gives one row per comment moved: the change count of an approval also counts the
/// trigger that bumps the content version.
pub(crate) const MOVE_PENDING_OF_SQL: &str = "UPDATE comments SET status = ?1, \
     edit_locked = CASE WHEN ?1 = 'approved' THEN 1 ELSE edit_locked END \
     WHERE id IN (SELECT id FROM comments INDEXED BY comments_commenter WHERE commenter_id = ?2 AND status = 'pending' \
                  ORDER BY created_at, id LIMIT ?3) \
     RETURNING id";
