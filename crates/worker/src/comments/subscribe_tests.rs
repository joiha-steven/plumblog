//! Reply subscriptions on real rows (`comment_subscriptions` with real comments, so these live
//! under comments/): the post-time insert's gate and caps, and the job's 24-hour cover with the
//! links' confirm-all and unsubscribe-all. Plans of the subscription-only statements are in
//! `d1/subscriptions_plan_tests.rs`.

use super::{MAX_PENDING, MAX_PENDING_PER_BROWSER, SUBSCRIBE_SQL};
use crate::comments::plan_tests::{plan, with_comments};
use crate::d1::subscriptions::{
    CLAIM_SQL, CONFIRM_ALL_SQL, COVER_SQL, PER_ADDRESS_MS, UNSUBSCRIBE_ALL_SQL,
};

/// The claim's 24-hour rule and the cover, on real rows: of two rows for one address the second
/// is refused and covered by the first mail (same time, still pending, out of the unsent index);
/// a row another run claimed is never touched; one confirm reaches both, one unsubscribe both.
#[test]
fn the_claim_refuses_a_second_mail_and_the_first_link_covers_it() {
    let c = with_comments();
    c.execute_batch(
        "INSERT INTO comments (id, post_id, author_name, body, status, created_at)
           VALUES (5002, 1, 'c', 'b', 'pending', 1), (5003, 1, 'c', 'b', 'pending', 1);",
    )
    .unwrap();
    for (comment, email) in [(5000, "r@b.c"), (5002, "r@b.c"), (5003, "s@b.c")] {
        c.execute(
            "INSERT INTO comment_subscriptions (comment_id, email, created_at) VALUES (?1, ?2, 0)",
            rusqlite::params![comment, email],
        )
        .unwrap();
    }
    let day = PER_ADDRESS_MS;
    let claim = |id: i64, now: i64| {
        c.execute(CLAIM_SQL, rusqlite::params![id, now, now - day])
            .unwrap()
    };
    let sent = |id: i64| -> (String, Option<i64>) {
        c.query_row(
            "SELECT status, confirm_sent_at FROM comment_subscriptions WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    };
    assert_eq!(claim(1, day), 1, "first mail to r@");
    assert_eq!(claim(1, day), 0, "a second run never claims it again");
    assert_eq!(c.execute(COVER_SQL, [1]).unwrap(), 0, "a claimed row stays");
    assert_eq!(claim(2, day + 1), 0, "same address within 24 hours");
    assert_eq!(c.execute(COVER_SQL, [2]).unwrap(), 1, "covered");
    assert_eq!(
        sent(2),
        ("pending".to_owned(), Some(day)),
        "the first mail's time"
    );
    assert_eq!(claim(3, day + 1), 1, "another address");
    assert_eq!(
        c.execute(CONFIRM_ALL_SQL, rusqlite::params!["r@b.c", 0])
            .unwrap(),
        2
    );
    assert_eq!(sent(3).0, "pending", "another address is untouched");
    assert_eq!(c.execute(UNSUBSCRIBE_ALL_SQL, ["r@b.c"]).unwrap(), 2);
}

/// The post-time insert seeks settings by key, the comment and its browser by key, counts only
/// through the pending and email indexes, and writes only while open: switch on, anonymity off,
/// the comment live, under both caps (an address that already confirmed skips the caps and is
/// active at once). One statement, so a post racing the anonymity switch leaves no address.
#[test]
fn the_subscribe_insert_writes_only_while_open_and_under_the_caps() {
    let c = with_comments();
    for l in plan(&c, SUBSCRIBE_SQL) {
        assert!(!l.starts_with("SCAN settings"), "{l}");
        assert!(
            !l.starts_with("SCAN") || l.contains("USING") || l.starts_with("SCAN CONSTANT ROW"),
            "{l}"
        );
    }
    let add = |id: i64, email: &str| {
        c.execute(
            SUBSCRIBE_SQL,
            rusqlite::params![id, email, 1, MAX_PENDING, MAX_PENDING_PER_BROWSER],
        )
        .unwrap()
    };
    let status = |id: i64| -> String {
        c.query_row(
            "SELECT status FROM comment_subscriptions WHERE comment_id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(add(5000, "r@b.c"), 0, "switch off");
    c.execute_batch(
        "INSERT INTO settings (key, value_json, updated_at) VALUES ('mail_replies', 'true', 0), ('anonymity', 'true', 0)",
    )
    .unwrap();
    assert_eq!(add(5000, "r@b.c"), 0, "anonymity on");
    c.execute_batch("DELETE FROM settings WHERE key = 'anonymity'")
        .unwrap();
    // Browser 1 owns 5000 and 5010..5013; 5014 is spam.
    c.execute_batch(
        "INSERT INTO comments (id, post_id, author_name, body, status, created_at, commenter_id)
           VALUES (5010, 1, 'c', 'b', 'pending', 1, 1), (5011, 1, 'c', 'b', 'pending', 1, 1),
                  (5012, 1, 'c', 'b', 'pending', 1, 1), (5013, 1, 'c', 'b', 'pending', 1, 1),
                  (5014, 1, 'c', 'b', 'spam', 1, 1);",
    )
    .unwrap();
    assert_eq!(add(5014, "r@b.c"), 0, "a spam comment");
    assert_eq!(add(5000, "r@b.c"), 1, "open");
    assert_eq!(add(5000, "r@b.c"), 0, "one row per comment");
    assert_eq!((add(5010, "s@b.c"), add(5011, "t@b.c")), (1, 1));
    assert_eq!(add(5012, "u@b.c"), 0, "the browser's fourth pending row");
    c.execute_batch("UPDATE comment_subscriptions SET status = 'active' WHERE email = 'r@b.c'")
        .unwrap();
    assert_eq!(add(5012, "r@b.c"), 1, "a confirmed address skips the cap");
    assert_eq!(status(5012), "active", "and is active at once");
    // Site-wide: other browsers' pending rows up to the cap.
    c.execute_batch("UPDATE comment_subscriptions SET status = 'active'")
        .unwrap();
    for i in 0..MAX_PENDING {
        c.execute(
            "INSERT INTO comment_subscriptions (comment_id, email, created_at) VALUES (?1, 'f@b.c', 1)",
            [i + 1],
        )
        .unwrap();
    }
    assert_eq!(add(5013, "v@b.c"), 0, "the site is full");
    c.execute_batch("DELETE FROM comment_subscriptions WHERE comment_id = 1")
        .unwrap();
    assert_eq!(add(5013, "v@b.c"), 1, "room for one");
}
