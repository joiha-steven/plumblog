//! SQL text on the `comments` table for callers that hold their own connection (the `blog`
//! CLI over D1's REST API). Text only, no I/O: the caller binds and runs it.

/// The media clean's rewrite of comment bodies: `body` and `body_html` are the caller's SQL
/// expressions for the new values, `when` its condition (which rows name a moved file, plus
/// the batch guard). Placeholders in them are the caller's, bound by the caller.
#[must_use]
pub fn media_rewrite(body: &str, body_html: &str, when: &str) -> String {
    format!("UPDATE comments SET body = {body}, body_html = {body_html} WHERE {when}")
}

/// Every comment row, counted (a full scan, as the media clean's rewrite reads them).
pub const COUNT: &str = "SELECT COUNT(*) FROM comments";

/// Seeds one approved comment for a test database outside this crate:
/// `?1` id (NULL for the next one), `?2` post id, `?3` author name, `?4` body, `?5` body HTML
/// (NULL for none).
pub const SEED_APPROVED: &str = "INSERT INTO comments \
     (id, post_id, author_name, body, body_html, status, created_at) \
     VALUES (?1, ?2, ?3, ?4, ?5, 'approved', 0)";

/// Appends `?2` to the body of comment `?1` (tests that add a reference to a seeded comment).
pub const APPEND_BODY: &str = "UPDATE comments SET body = body || ?2 WHERE id = ?1";

/// Every comment's body and body HTML (`-` for none) in id order, one string; `-` when there
/// are no comments. For tests that compare the table before and after a change.
pub const ALL_BODIES: &str = "SELECT coalesce(group_concat(t, ' | '), '-') FROM \
     (SELECT body || ':' || coalesce(body_html, '-') AS t FROM comments ORDER BY id)";

/// The body of comment `id`.
#[must_use]
pub fn body_of(id: i64) -> String {
    format!("SELECT body FROM comments WHERE id = {id}")
}
