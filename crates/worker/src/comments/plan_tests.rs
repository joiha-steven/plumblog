//! Migration 0041's statements under `EXPLAIN QUERY PLAN` on real SQLite, every migration
//! applied, no ANALYZE (D1 has none, so this is the plan D1 gets): the commenter lookup seeks
//! the unique `key_hash` index, every by-id write seeks the primary key, and the foreign key
//! actions of the three new `comments` columns find their children by a partial index. A
//! parent delete without those indexes reads all of `comments` once per deleted parent: the
//! delete tests count full-scan steps and fail then (proved red by dropping the index).

use rusqlite::{Connection, StatementStatus};

pub(crate) fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    for f in files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "sql"))
    {
        c.execute_batch(&std::fs::read_to_string(f).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
    }
    c
}

pub(crate) fn plan(c: &Connection, sql: &str) -> Vec<String> {
    let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    // The statement's own count: a numbered parameter (`?2`) may appear more than once.
    let args = vec![rusqlite::types::Value::Integer(1); st.parameter_count()];
    st.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Every plan line of `sql` must be a SEARCH (no SCAN of a table), and one must name `want`.
fn seeks(c: &Connection, sql: &str, want: &str) {
    let lines = plan(c, sql);
    assert!(
        lines
            .iter()
            .all(|l| !l.starts_with("SCAN") || l.starts_with("SCAN CONSTANT ROW")),
        "scan in {sql}: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains(want)),
        "{sql}: want {want}, got {lines:?}"
    );
}

#[test]
fn commenter_lookups_seek_an_index() {
    let c = db();
    let key = "INDEX sqlite_autoindex_commenters_1 (key_hash=?)";
    seeks(
        &c,
        "SELECT id, key_hash, name, status, created_at FROM commenters WHERE key_hash = ?",
        key,
    );
    seeks(
        &c,
        "SELECT 1 WHERE NOT EXISTS (SELECT 1 FROM commenters WHERE key_hash = ?)",
        key,
    );
    let pk = "SEARCH commenters USING INTEGER PRIMARY KEY (rowid=?)";
    seeks(&c, "UPDATE commenters SET status = ? WHERE id = ?", pk);
    seeks(
        &c,
        "UPDATE commenters SET status = 'trusted' WHERE id = ? AND status = 'new'",
        pk,
    );
}

#[test]
fn comment_reads_and_writes_seek_by_key() {
    let c = db();
    let pk = "SEARCH comments USING INTEGER PRIMARY KEY (rowid=?)";
    seeks(&c, "SELECT id FROM comments WHERE id = ?", pk);
    seeks(
        &c,
        "UPDATE comments SET body = ?, body_html = ?, edited_at = ? WHERE id = ? AND edit_locked = 0 AND status IN ('pending', 'approved')",
        pk,
    );
    seeks(
        &c,
        "UPDATE comments SET status = ?, edit_locked = CASE WHEN status != 'approved' AND ? = 'approved' THEN 1 ELSE edit_locked END WHERE id = ?",
        pk,
    );
    seeks(
        &c,
        "UPDATE comments SET status = 'trashed' WHERE id = ? AND edit_locked = 0 AND status IN ('pending', 'approved')",
        pk,
    );
    // The reply's same-post guard.
    seeks(
        &c,
        "SELECT 1 WHERE EXISTS (SELECT 1 FROM comments WHERE id = ? AND post_id = ?)",
        "SEARCH comments EXISTS USING INTEGER PRIMARY KEY (rowid=?)",
    );
    // A page's approved comments and the moderation queue keep their old indexes.
    seeks(
        &c,
        "SELECT id FROM comments WHERE post_id = ? AND status = ? ORDER BY created_at DESC, id DESC LIMIT ?",
        "comments_post",
    );
}

/// Full-scan steps one delete takes (the foreign key actions included).
pub(crate) fn fullscan_steps(c: &Connection, sql: &str) -> i32 {
    let mut st = c.prepare(sql).unwrap();
    st.execute([]).unwrap();
    st.get_status(StatementStatus::FullscanStep)
}

pub(crate) fn with_comments() -> Connection {
    let c = db();
    c.execute_batch(
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at)
           VALUES (1, 'a', 'a', 'A', 'owner', 0, 0), (2, 'b', 'b', 'B', 'writer', 0, 0);
         INSERT INTO commenters (id, key_hash, name, created_at) VALUES (1, 'k', 'C', 0);
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at,
           author_id, title, markdown, html, created_at, updated_at)
           VALUES (1, 'post', 1, 'en', 'p', 'published', 1, 1, 't', 'm', 'h', 1, 1);",
    )
    .unwrap();
    // 3000 comments of other browsers/authors: what a scan would have to read.
    for i in 0..3000 {
        c.execute(
            "INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES (1, 'x', 'y', 'approved', ?)",
            [i],
        )
        .unwrap();
    }
    // The three targets, each owning one comment.
    c.execute_batch(
        "INSERT INTO comments (id, post_id, author_name, body, status, created_at, commenter_id, author_user_id)
           VALUES (5000, 1, 'c', 'b', 'approved', 1, 1, 2);
         INSERT INTO comments (id, post_id, author_name, body, status, created_at, reply_to_id)
           VALUES (5001, 1, 'c', 'b', 'approved', 1, 5000);",
    )
    .unwrap();
    c
}

#[test]
fn deleting_a_commenter_finds_its_comments_by_index() {
    let c = with_comments();
    let steps = fullscan_steps(&c, "DELETE FROM commenters WHERE id = 1");
    assert_eq!(steps, 0, "commenter delete scanned comments");
}

#[test]
fn deleting_a_user_finds_its_replies_by_index() {
    let c = with_comments();
    let steps = fullscan_steps(&c, "DELETE FROM users WHERE id = 2");
    assert_eq!(steps, 0, "user delete scanned comments");
}

#[test]
fn deleting_a_comment_finds_its_answers_by_index() {
    let c = with_comments();
    let steps = fullscan_steps(&c, "DELETE FROM comments WHERE id = 5000");
    assert_eq!(steps, 0, "comment delete scanned comments");
}

#[test]
fn the_comment_update_trigger_body_seeks_the_site_row() {
    let c = db();
    seeks(
        &c,
        "UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now')) WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))",
        "SEARCH site USING INTEGER PRIMARY KEY (rowid=?)",
    );
}

/// `GET <post>/comments/mine`: one browser's comments on one post come from the partial
/// `comments_commenter` index, never a scan of every comment.
#[test]
fn a_browsers_own_comments_seek_the_commenter_index() {
    let c = db();
    seeks(
        &c,
        "SELECT id FROM comments WHERE commenter_id = ?1 AND post_id = ?2 AND status IN ('pending', 'approved') ORDER BY created_at, id LIMIT 50",
        "comments_commenter",
    );
}

/// The plan lines of a statement with `n` numbered parameters (`?1`..`?n`), each bound to 1.
fn plan_numbered(c: &Connection, sql: &str, n: usize) -> Vec<String> {
    let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let args = vec![rusqlite::types::Value::Integer(1); n];
    st.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The threads view's first query walks the status index (never a table scan) and each
/// "is there an older comment of this thread" check is a seek, not a read of every comment.
#[test]
fn the_threads_page_walks_the_status_index_and_each_thread_check_seeks() {
    let c = db();
    let lines = plan_numbered(&c, super::thread_sql::THREAD_FIRSTS_SQL, 4);
    assert!(
        lines.iter().all(|l| !l.starts_with("SCAN comments")),
        "table scan in {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains("comments_status")),
        "the page must come from comments_status: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("comments_parent") || l.contains("INTEGER PRIMARY KEY")),
        "the thread check must seek: {lines:?}"
    );
}

/// Reading the threads of a page: only seeks by root id and by `comments_parent`.
#[test]
fn the_thread_bodies_come_from_seeks_by_root_and_parent() {
    let c = db();
    let lines = plan_numbered(&c, super::thread_sql::THREAD_COMMENTS_SQL, 2);
    assert!(
        lines
            .iter()
            .all(|l| !l.starts_with("SCAN comments") && !l.starts_with("SCAN x")),
        "table scan in {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains("comments_parent")),
        "{lines:?}"
    );
}

/// A trust or block press reads and writes one browser's pending rows through the partial
/// `comments_commenter` index, never a scan of every comment.
#[test]
fn a_browser_press_seeks_the_commenter_index() {
    let c = db();
    for (sql, n) in [
        (super::browser_sql::COUNT_PENDING_OF_SQL, 2),
        (super::browser_sql::MOVE_PENDING_OF_SQL, 3),
    ] {
        let lines = plan_numbered(&c, sql, n);
        assert!(
            lines.iter().all(|l| !l.starts_with("SCAN comments")),
            "table scan in {lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("comments_commenter")),
            "{lines:?}"
        );
    }
}

/// The owner notice's reads (comments phase C5) touch only the partial `comments_pending_id`
/// index and the posts' primary key: a pending window and the pending count never walk
/// `comments_status`, `comments_post` or the table, however many approved comments there are.
/// The count scans the partial index itself (bounded by its LIMIT); nothing else may scan.
fn only_pending_index(lines: &[String]) {
    assert!(
        lines.iter().any(|l| l.contains("comments_pending_id")),
        "no pending index: {lines:?}"
    );
    for l in lines {
        // The capped count reads the partial index into a subquery (at most its LIMIT rows).
        if l.starts_with("SCAN")
            && !l.contains("comments_pending_id")
            && !l.starts_with("SCAN (subquery")
        {
            panic!("scans something else than the partial index: {l}: {lines:?}");
        }
        assert!(
            !l.contains("comments_status") && !l.contains("comments_post"),
            "walks a whole-table index: {l}"
        );
    }
}

#[test]
fn the_pending_window_reads_only_the_pending_index() {
    let c = db();
    let lines = plan_numbered(&c, super::notice_sql::PENDING_AFTER_SQL, 3);
    only_pending_index(&lines);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("SEARCH c USING") && l.contains("comments_pending_id")),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("SEARCH p USING INTEGER PRIMARY KEY")),
        "{lines:?}"
    );
}

/// The cron gate's twin of the notice read (`crates/worker/js/entry.mjs`, `due`): is there a
/// pending comment above some subscribed webhook's cursor? Same index, one row at most.
#[test]
fn the_gates_pending_check_reads_only_the_pending_index() {
    let c = db();
    let sql = "SELECT EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1 \
               AND (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.pending,%' \
               AND EXISTS (SELECT 1 FROM comments c INDEXED BY comments_pending_id \
               WHERE c.status = 'pending' AND c.id > w.comment_cursor))";
    let lines = plan(&c, sql);
    assert!(
        lines.iter().any(|l| l.contains("comments_pending_id")),
        "{lines:?}"
    );
    for l in &lines {
        assert!(
            !l.contains("comments_status") && !l.contains("comments_post"),
            "walks a whole-table index: {l}"
        );
    }
}

/// The gate's mail half (`entry.mjs`, `due`): the digest is due when it is on, both addresses are
/// stored, it is past its spacing, and a pending comment is above its cursor. Same partial index, one row at most.
#[test]
fn the_gates_mail_check_reads_only_the_pending_index() {
    let c = db();
    let sql = "SELECT EXISTS (SELECT 1 FROM mail_state m WHERE m.next_at_ms <= 1 \
               AND (SELECT value_json FROM settings WHERE key = 'mail_comments') = 'true' \
               AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_to') \
               AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_from') \
               AND EXISTS (SELECT 1 FROM comments c INDEXED BY comments_pending_id \
               WHERE c.status = 'pending' AND c.id > m.comment_cursor))";
    let lines = plan(&c, sql);
    assert!(
        lines.iter().any(|l| l.contains("comments_pending_id")),
        "{lines:?}"
    );
    for l in &lines {
        assert!(
            !l.contains("comments_status") && !l.contains("comments_post"),
            "walks a whole-table index: {l}"
        );
    }
}

/// The gate's subscription half (`entry.mjs`, `due`): an unsent pending row while the switch is
/// on reads only the unsent index, an expired pending row only the pending-age index; neither
/// walks the confirmed rows. Without its `INDEXED BY` the first walks the age index.
#[test]
fn the_gates_subscription_check_reads_only_partial_indexes() {
    let c = db();
    let sql = "SELECT ((SELECT value_json FROM settings WHERE key = 'mail_replies') = 'true' \
               AND EXISTS (SELECT 1 FROM comment_subscriptions INDEXED BY comment_subscriptions_unsent \
               WHERE status = 'pending' AND confirm_sent_at IS NULL)) \
               OR EXISTS (SELECT 1 FROM comment_subscriptions WHERE status = 'pending' AND created_at < ?1 - 604800000)";
    let lines = plan(&c, sql);
    let on = |i: &str| lines.iter().filter(|l| l.contains(i)).count();
    assert_eq!(on("comment_subscriptions_unsent"), 1, "{lines:?}");
    assert_eq!(on("comment_subscriptions_pending_age"), 1, "{lines:?}");
    for l in &lines {
        assert!(
            !l.contains("comment_subscriptions") || l.contains("comment_subscriptions_"),
            "reads the table: {l}"
        );
        assert!(!l.starts_with("SCAN settings"), "{l}");
    }
}

/// Where a webhook that starts listening begins (`newest_pending`): the last entry of the
/// partial index, not a scan of the table.
#[test]
fn the_newest_pending_id_reads_the_pending_index_end() {
    let c = db();
    let lines = plan(&c, super::notice_sql::NEWEST_PENDING_SQL);
    assert!(
        lines.iter().any(|l| l.contains("comments_pending_id")),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .all(|l| !l.starts_with("SCAN comments") || l.contains("comments_pending_id")),
        "{lines:?}"
    );
}

/// The cron's outbox read (migration 0046, `events::EVENT_ROWS_SQL`): the outbox is scanned in id
/// order (it holds only what waits for the next run), every join is a primary-key SEARCH, never a
/// scan of `comments` or `posts`.
#[test]
fn the_comment_events_read_joins_by_primary_key() {
    let c = db();
    let lines = plan(&c, super::events::EVENT_ROWS_SQL);
    for l in &lines {
        assert!(
            !(l.starts_with("SCAN comments")
                || l.starts_with("SCAN posts")
                || l.starts_with("SCAN a")
                || l.starts_with("SCAN c")
                || l.starts_with("SCAN p")),
            "scans a content table: {l}"
        );
    }
    assert!(lines.iter().any(|l| l.contains("SCAN e")), "{lines:?}");
    assert!(
        lines.iter().filter(|l| l.contains("SEARCH")).count() >= 3,
        "{lines:?}"
    );
}

/// The triggers' only read besides the outbox insert: whether any enabled webhook listens.
/// `webhooks` is a few rows by design (the admin caps it), so a scan of it is the plan.
#[test]
fn the_comment_events_trigger_reads_only_the_webhooks_table() {
    let c = db();
    c.execute_batch(
        "INSERT INTO users (id, login, slug, display_name, role, password_hash, created_at, updated_at) VALUES (1, 'o', 'o', 'O', 'owner', 'x', 0, 0);\
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES (1, 'post', 1, 'en', 'p', 'published', 0, 1, 'P', 'x', '<p>x</p>', 0, 0);",
    )
    .unwrap();
    // No webhook: an approved comment writes no outbox row.
    c.execute_batch("INSERT INTO comments (id, post_id, author_name, body, status, created_at) VALUES (1, 1, 'A', 'b', 'approved', 0)")
        .unwrap();
    let rows = |c: &Connection| -> i64 {
        c.query_row("SELECT count(*) FROM comment_events", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(rows(&c), 0);
    c.execute_batch("INSERT INTO webhooks (id, url, events, secret, enabled, created_at) VALUES (1, 'https://x.example/h', 'post.published, comment.replied', '', 1, 0)")
        .unwrap();
    c.execute_batch("INSERT INTO comments (id, post_id, author_name, body, status, created_at) VALUES (2, 1, 'A', 'b', 'pending', 0)")
        .unwrap();
    assert_eq!(rows(&c), 0, "pending is not an event");
    c.execute_batch("UPDATE comments SET status = 'approved' WHERE id = 2")
        .unwrap();
    assert_eq!(rows(&c), 1, "approval, with a listening webhook");
    c.execute_batch("UPDATE comments SET body = 'edited' WHERE id = 2; UPDATE comments SET status = 'approved' WHERE id = 2")
        .unwrap();
    assert_eq!(
        rows(&c),
        1,
        "an edit, or approved to approved, is not a new event"
    );
    // The Worker's own status statement locks editing at the first approval: a second approval
    // after trash or spam is not announced again.
    let set = "UPDATE comments SET status = ?1, edit_locked = CASE WHEN status != 'approved' AND ?1 = 'approved' THEN 1 ELSE edit_locked END WHERE id = ?2";
    c.execute_batch("INSERT INTO comments (id, post_id, author_name, body, status, created_at) VALUES (5, 1, 'A', 'b', 'pending', 0), (4, 1, 'A', 'b', 'spam', 0)")
        .unwrap();
    c.execute(set, rusqlite::params!["approved", 5]).unwrap();
    assert_eq!(rows(&c), 2, "first approval");
    c.execute(set, rusqlite::params!["trashed", 5]).unwrap();
    c.execute(set, rusqlite::params!["approved", 5]).unwrap();
    assert_eq!(
        rows(&c),
        2,
        "approved, trashed, approved is still one event"
    );
    c.execute(set, rusqlite::params!["approved", 4]).unwrap();
    assert_eq!(
        rows(&c),
        3,
        "spam to approved, a comment never announced, is"
    );
    c.execute_batch("UPDATE webhooks SET enabled = 0; INSERT INTO comments (id, post_id, author_name, body, status, created_at) VALUES (3, 1, 'A', 'b', 'approved', 0)")
        .unwrap();
    assert_eq!(rows(&c), 3, "a paused webhook does not listen");
}

/// Deleting a comment removes its subscription through the unique `comment_id` index, never
/// by reading every subscription.
#[test]
fn deleting_a_comment_finds_its_subscription_by_index() {
    let c = with_comments();
    for i in 0..3000 {
        c.execute(
            "INSERT INTO comment_subscriptions (comment_id, email, created_at) VALUES (?, 'a@b.c', 0)",
            [i + 1],
        )
        .unwrap();
    }
    c.execute_batch(
        "INSERT INTO comment_subscriptions (comment_id, email, created_at) VALUES (5001, 'r@b.c', 0)",
    )
    .unwrap();
    assert_eq!(
        fullscan_steps(&c, "DELETE FROM comments WHERE id = 5001"),
        0
    );
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM comment_subscriptions WHERE comment_id = 5001",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0, "the cascade removed the row");
}
