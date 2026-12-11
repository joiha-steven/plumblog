//! The reply-notice outbox on real SQLite (migration 0048 and `reply_mail::ROWS_SQL`): who the
//! trigger queues, and who the job's read lets through.

use super::reply_mail::{ROWS_SQL, STATE_SQL};
use crate::comments::plan_tests::{plan, with_comments};
use rusqlite::{Connection, params};

/// `with_comments` plus the switch on and an active subscription on comment 5000 (by commenter
/// 1, an approved comment on post 1).
fn on() -> Connection {
    let c = with_comments();
    c.execute_batch(
        "INSERT INTO settings (key, value_json, updated_at) VALUES ('mail_replies', 'true', 0);
         INSERT INTO comment_subscriptions (comment_id, email, status, created_at)
           VALUES (5000, 'a@b.c', 'active', 1);",
    )
    .unwrap();
    c
}

fn queued(c: &Connection) -> i64 {
    c.query_row("SELECT count(*) FROM comment_reply_mail", [], |r| r.get(0))
        .unwrap()
}

fn reply(c: &Connection, id: i64, status: &str, parent: i64, commenter: Option<i64>) {
    c.execute(
        "INSERT INTO comments (id, post_id, parent_id, author_name, body, status, created_at, commenter_id)
         VALUES (?1, 1, ?2, 'Mia', 'a reply', ?3, 2, ?4)",
        params![id, parent, status, commenter],
    )
    .unwrap();
}

#[test]
fn an_approved_reply_to_a_subscribed_comment_is_queued_once() {
    let c = on();
    reply(&c, 6000, "approved", 5000, None);
    assert_eq!(queued(&c), 1);
    // A reply to a comment nobody follows, or a top-level comment, queues nothing.
    reply(&c, 6001, "approved", 5001, None);
    c.execute(
        "INSERT INTO comments (id, post_id, author_name, body, status, created_at)
         VALUES (6002, 1, 'x', 'top', 'approved', 3)",
        [],
    )
    .unwrap();
    assert_eq!(queued(&c), 1);
}

#[test]
fn nothing_is_queued_for_a_pending_row_a_waiting_reply_or_the_switch_off() {
    let c = on();
    c.execute("UPDATE comment_subscriptions SET status = 'pending'", [])
        .unwrap();
    reply(&c, 6000, "approved", 5000, None);
    assert_eq!(queued(&c), 0, "the subscription is not confirmed");
    c.execute("UPDATE comment_subscriptions SET status = 'active'", [])
        .unwrap();
    reply(&c, 6001, "pending", 5000, None);
    assert_eq!(queued(&c), 0, "a waiting reply is not public yet");
    c.execute("UPDATE settings SET value_json = 'false'", [])
        .unwrap();
    reply(&c, 6002, "approved", 5000, None);
    assert_eq!(queued(&c), 0, "the switch is off");
}

#[test]
fn the_first_approval_queues_a_reply_and_a_later_one_does_not() {
    let c = on();
    reply(&c, 6000, "pending", 5000, None);
    c.execute(
        "UPDATE comments SET status = 'approved', edit_locked = 1 WHERE id = 6000",
        [],
    )
    .unwrap();
    assert_eq!(queued(&c), 1);
    c.execute("DELETE FROM comment_reply_mail", []).unwrap();
    // As the app writes it: the first approval sets `edit_locked`, so spam -> approved is silent.
    c.execute("UPDATE comments SET status = 'spam' WHERE id = 6000", [])
        .unwrap();
    c.execute(
        "UPDATE comments SET status = 'approved' WHERE id = 6000",
        [],
    )
    .unwrap();
    assert_eq!(queued(&c), 0);
}

fn rows(c: &Connection) -> Vec<(i64, Option<String>)> {
    let mut st = c.prepare(ROWS_SQL).unwrap();
    st.query_map([3], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(8)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn the_read_names_the_subscriber_and_never_the_replys_own_author() {
    let c = on();
    reply(&c, 6000, "approved", 5000, None);
    assert_eq!(rows(&c), vec![(1, Some("a@b.c".to_owned()))]);
    // The same browser answers its own comment (5000 was written by commenter 1).
    reply(&c, 6001, "approved", 5000, Some(1));
    assert_eq!(rows(&c)[1], (2, None));
    // Another browser, but it subscribed with the same address.
    c.execute_batch(
        "INSERT INTO commenters (id, key_hash, name, created_at) VALUES (2, 'k2', 'D', 0);",
    )
    .unwrap();
    reply(&c, 6002, "approved", 5000, Some(2));
    c.execute(
        "INSERT INTO comment_subscriptions (comment_id, email, status, created_at)
         VALUES (6002, 'a@b.c', 'pending', 3)",
        [],
    )
    .unwrap();
    assert_eq!(rows(&c)[2], (3, None));
}

#[test]
fn the_read_drops_what_can_no_longer_be_announced() {
    let c = on();
    reply(&c, 6000, "approved", 5000, None);
    reply(&c, 6001, "approved", 5000, None);
    reply(&c, 6002, "approved", 5000, None);
    c.execute("UPDATE comments SET status = 'trashed' WHERE id = 6000", [])
        .unwrap();
    c.execute("DELETE FROM comments WHERE id = 6001", [])
        .unwrap();
    c.execute("UPDATE posts SET status = 'draft'", []).unwrap();
    assert_eq!(rows(&c).iter().filter(|r| r.1.is_some()).count(), 0);
    c.execute("UPDATE posts SET status = 'published'", [])
        .unwrap();
    c.execute("DELETE FROM comment_subscriptions", []).unwrap();
    assert_eq!(rows(&c).iter().filter(|r| r.1.is_some()).count(), 0);
}

/// The read reaches comments, posts and subscriptions by key, and the state read the outbox by
/// its key: nothing scans a table of the site's size.
#[test]
fn the_reads_seek_by_key() {
    let c = with_comments();
    for sql in [ROWS_SQL, STATE_SQL] {
        for l in plan(&c, sql) {
            assert!(
                !l.starts_with("SCAN")
                    || l.starts_with("SCAN o")
                    || l.starts_with("SCAN comment_reply_mail")
                    || l == "SCAN CONSTANT ROW",
                "{sql}: {l}"
            );
        }
    }
}
