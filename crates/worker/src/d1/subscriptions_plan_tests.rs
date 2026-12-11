//! Migration 0047's queries under `EXPLAIN QUERY PLAN` on real SQLite (every migration
//! applied, no ANALYZE, as on D1): each reads one partial index of `comment_subscriptions`
//! and never the table, so the cron's wake-up check and the job stay cheap however many
//! confirmed subscriptions a site has. The job's and the links' statements are the real consts.

use rusqlite::Connection;

use super::subscriptions::{
    CLAIM_SQL, CONFIRM_ALL_SQL, COVER_SQL, LINK_ROW_SQL, PURGE_SQL, SUBS_STATE_SQL,
    UNSUBSCRIBE_ALL_SQL,
};
use crate::comments::plan_tests::{db, plan};
use crate::comments::subscribe::UNSENT_SQL;

/// Every plan line on `comment_subscriptions` goes through `index` (a scan of a partial index
/// reads only its rows); nothing scans the table or another index.
fn only_index(c: &Connection, sql: &str, index: &str) {
    let lines = plan(c, sql);
    assert!(
        lines.iter().any(|l| l.contains(index)),
        "{sql}: want {index}, got {lines:?}"
    );
    for l in &lines {
        if l.contains("comment_subscriptions")
            && !l.starts_with("SEARCH comment_subscriptions USING INTEGER PRIMARY KEY")
        {
            assert!(
                l.contains(index),
                "{sql}: reads past {index}: {l}: {lines:?}"
            );
        }
        assert!(
            !l.starts_with("SCAN") || l.contains("USING") || l.starts_with("SCAN CONSTANT ROW"),
            "{sql}: table scan: {l}"
        );
    }
}

const UNSENT: &str = "comment_subscriptions_unsent";
const AGE: &str = "comment_subscriptions_pending_age";
const SENT: &str = "comment_subscriptions_sent_email";
const EMAIL: &str = "comment_subscriptions_email";

#[test]
fn the_next_confirmations_read_the_unsent_index() {
    let c = db();
    only_index(&c, UNSENT_SQL, UNSENT);
    let joined = plan(&c, UNSENT_SQL);
    assert!(
        joined
            .iter()
            .any(|l| l.contains("SEARCH c USING INTEGER PRIMARY KEY"))
            && joined
                .iter()
                .any(|l| l.contains("SEARCH p USING INTEGER PRIMARY KEY")),
        "{joined:?}"
    );
    only_index(
        &c,
        // Left to itself the planner takes the pending-age index here and reads every pending
        // row already mailed before it finds an unsent one: the cron's wake check must name it.
        "SELECT EXISTS (SELECT 1 FROM comment_subscriptions INDEXED BY comment_subscriptions_unsent \
         WHERE status = 'pending' AND confirm_sent_at IS NULL)",
        UNSENT,
    );
}

#[test]
fn the_expiry_and_the_off_switch_read_the_pending_index() {
    let c = db();
    let expired = "status = 'pending' AND created_at < ?";
    only_index(
        &c,
        &format!("SELECT EXISTS (SELECT 1 FROM comment_subscriptions WHERE {expired})"),
        AGE,
    );
    only_index(&c, PURGE_SQL, AGE);
    only_index(&c, super::subscriptions::DROP_PENDING_SQL, AGE);
}

#[test]
fn the_claim_seeks_its_row_and_the_24h_rule_seeks_the_email_index() {
    let c = db();
    only_index(&c, CLAIM_SQL, SENT);
}

/// The job's first read: settings by key, and each EXISTS through its own partial index.
#[test]
fn the_job_state_reads_settings_by_key_and_two_partial_indexes() {
    let c = db();
    let lines = plan(&c, SUBS_STATE_SQL);
    for want in [UNSENT, AGE] {
        assert!(lines.iter().any(|l| l.contains(want)), "{want}: {lines:?}");
    }
    for l in &lines {
        assert!(
            !l.starts_with("SCAN")
                || l.contains("USING INDEX comment_subscriptions_")
                || l == "SCAN CONSTANT ROW",
            "{l}: {lines:?}"
        );
    }
}

/// A link's confirm and unsubscribe reach every row of its address through the email index.
#[test]
fn confirm_all_and_unsubscribe_all_seek_the_email_index() {
    let c = db();
    only_index(&c, CONFIRM_ALL_SQL, EMAIL);
    only_index(&c, UNSUBSCRIBE_ALL_SQL, EMAIL);
}

/// The links read one row, and the cover changes one, by its primary key.
#[test]
fn the_links_and_the_cover_seek_the_row_by_key() {
    let c = db();
    for sql in [LINK_ROW_SQL, COVER_SQL] {
        let lines = plan(&c, sql);
        assert!(
            lines.iter().any(|l| (l.starts_with("SEARCH s ")
                || l.starts_with("SEARCH comment_subscriptions "))
                && l.contains("USING INTEGER PRIMARY KEY")),
            "{sql}: {lines:?}"
        );
        assert!(
            lines.iter().all(|l| !l.starts_with("SCAN comment")),
            "{lines:?}"
        );
    }
}
