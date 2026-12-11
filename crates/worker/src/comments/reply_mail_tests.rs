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
    c.query_row(
        "SELECT count(*) FROM comment_reply_mail WHERE state = 'queued'",
        [],
        |r| r.get(0),
    )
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
    mark_all_sent(&c);
    // The outbox remembers the notice, so spam -> approved is silent.
    c.execute("UPDATE comments SET status = 'spam' WHERE id = 6000", [])
        .unwrap();
    c.execute(
        "UPDATE comments SET status = 'approved' WHERE id = 6000",
        [],
    )
    .unwrap();
    assert_eq!(queued(&c), 0);
}

/// A reply stored already approved (a trusted browser, the owner) never sets `edit_locked`, so
/// the notice must be remembered by the outbox itself: trash and approve again queues nothing.
#[test]
fn a_reply_stored_approved_is_not_announced_again_after_trash_and_approve() {
    let c = on();
    reply(&c, 6000, "approved", 5000, None);
    assert_eq!(queued(&c), 1);
    mark_all_sent(&c); // the job mailed it
    c.execute("UPDATE comments SET status = 'trashed' WHERE id = 6000", [])
        .unwrap();
    c.execute(
        "UPDATE comments SET status = 'approved' WHERE id = 6000",
        [],
    )
    .unwrap();
    assert_eq!(queued(&c), 0, "no second notice");
    assert_eq!(total(&c), 1);
}

fn total(c: &Connection) -> i64 {
    c.query_row("SELECT count(*) FROM comment_reply_mail", [], |r| r.get(0))
        .unwrap()
}

fn mark_all_sent(c: &Connection) {
    c.execute(
        "UPDATE comment_reply_mail SET state = 'sent', done_at = 1",
        [],
    )
    .unwrap();
}

fn rows(c: &Connection) -> Vec<(i64, Option<String>)> {
    let mut st = c.prepare(ROWS_SQL).unwrap();
    st.query_map([3, 0, 0], |r| {
        Ok((r.get(0)?, r.get::<_, Option<String>>(11)?))
    })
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

/// A refused send goes back to the queue until it has used its claims, then it is `failed`.
#[test]
fn a_refused_send_is_tried_again_and_then_given_up() {
    use super::reply_mail::{CLAIM_SQL, MAX_ATTEMPTS, RETRY_SQL};
    let c = on();
    reply(&c, 6000, "approved", 5000, None);
    for n in 1..=MAX_ATTEMPTS {
        assert_eq!(queued(&c), 1, "claim {n}: still queued");
        assert_eq!(
            c.execute(CLAIM_SQL, params![1, 10, 1, 0, 0, 100]).unwrap(),
            1
        );
        assert_eq!(queued(&c), 0, "claimed: nobody else takes it");
        assert_eq!(
            c.execute(CLAIM_SQL, params![1, 10, 1, 0, 0, 100]).unwrap(),
            0
        );
        c.execute(RETRY_SQL, params![1, MAX_ATTEMPTS]).unwrap();
    }
    let state: String = c
        .query_row("SELECT state FROM comment_reply_mail", [], |r| r.get(0))
        .unwrap();
    assert_eq!(state, "failed");
}

/// A subscription that got a notice within the hour shows as `recent`; the cap counts the day.
#[test]
fn a_notice_within_the_hour_marks_the_subscription_recent() {
    let c = on();
    reply(&c, 6000, "approved", 5000, None);
    reply(&c, 6001, "approved", 5000, None);
    c.execute(
        "UPDATE comment_reply_mail SET state = 'sent', done_at = 100, sub_id = 1 WHERE id = 1",
        [],
    )
    .unwrap();
    let recent = |since: i64| -> bool {
        let mut st = c.prepare(ROWS_SQL).unwrap();
        st.query_row([3, since, 0], |r| r.get::<_, bool>(3))
            .unwrap()
    };
    assert!(recent(50), "sent at 100, window since 50");
    assert!(!recent(150), "sent before the window");
    let today: i64 = c.query_row(STATE_SQL, [50], |r| r.get(7)).unwrap();
    assert_eq!(today, 1);
}

/// The cron gate (`entry.mjs`) repeats the day's cap; the two must agree.
#[test]
fn the_gate_repeats_the_daily_cap() {
    let js = include_str!("../../js/entry.mjs");
    assert!(js.contains(&format!("86400000) < {}", super::reply_mail::DAILY_CAP)));
}

/// The claim itself checks the hour and the day's cap, so two overlapping runs cannot both pass:
/// a subscription that got a notice since `?4`, or a day that has `?6` already, refuses it.
#[test]
fn the_claim_refuses_a_second_notice_in_the_hour_and_a_full_day() {
    use super::reply_mail::CLAIM_SQL;
    let c = on();
    reply(&c, 6000, "approved", 5000, None);
    reply(&c, 6001, "approved", 5000, None);
    // Row 1 goes out; row 2 is for the same subscription within the hour.
    assert_eq!(
        c.execute(CLAIM_SQL, params![1, 1000, 1, 0, 0, 100])
            .unwrap(),
        1
    );
    assert_eq!(
        c.execute(CLAIM_SQL, params![2, 1001, 1, 500, 0, 100])
            .unwrap(),
        0,
        "the hour"
    );
    assert_eq!(queued(&c), 1, "it waits for the next run");
    // Another subscription is not held back by the hour, but by a full day.
    assert_eq!(
        c.execute(CLAIM_SQL, params![2, 1001, 9, 500, 0, 1])
            .unwrap(),
        0,
        "the cap is 1 and one went out"
    );
    assert_eq!(
        c.execute(CLAIM_SQL, params![2, 1001, 9, 500, 0, 2])
            .unwrap(),
        1
    );
}

/// A row queued before `?3` reads as expired.
#[test]
fn a_row_older_than_a_day_reads_as_expired() {
    let c = on();
    reply(&c, 6000, "approved", 5000, None);
    c.execute("UPDATE comment_reply_mail SET created_at = 100", [])
        .unwrap();
    let expired = |cut: i64| -> bool {
        let mut st = c.prepare(ROWS_SQL).unwrap();
        st.query_row([3, 0, cut], |r| r.get::<_, bool>(2)).unwrap()
    };
    assert!(expired(200));
    assert!(!expired(50));
}
