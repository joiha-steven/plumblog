//! The cron, webhook-queue and upkeep SQL on real SQLite with every migration applied and no
//! ANALYZE (D1 has none): each statement plans on the index it is meant to, and the
//! statements that queue webhook deliveries inside a post write's batch commit them with the
//! write or not at all.

use plumblog_model::PostId;
use plumblog_store::NewDelivery;
use rusqlite::{Connection, params_from_iter, types::Value};

use super::auth::EXPIRED_SESSIONS_SQL;
use super::post_save::{KEEP_REVISIONS, NEW_POST_ID, prune_revisions_sql};
use super::posts::{DUE_POSTS_SQL, DuePost, PUBLISH_ONE_SQL, picked_json, publish_sql};
use super::reader_sql::plans::db;
use super::webhooks::{PRUNE_SQL, PostDelivery, queue_json, queue_sql};

/// The cron gate's query in `crates/worker/js/entry.mjs` (`due`), as written there.
const GATE_POSTS: &str =
    "EXISTS (SELECT 1 FROM posts WHERE status = 'scheduled' AND published_at <= ?1)";

/// The plan's `detail` lines, every parameter (`?` or `?N`) bound to 1.
fn joined(c: &Connection, sql: &str) -> String {
    let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let n = st.parameter_count();
    let args = std::iter::repeat_n(Value::Integer(1), n);
    st.query_map(params_from_iter(args), |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>()
        .join("\n")
}

/// 0..=n scheduled posts among the 2,000 of `db()`, every one due.
fn with_scheduled(c: &Connection, n: i64) {
    c.execute(
        "UPDATE posts SET status = 'scheduled' WHERE id % 7 = 0 AND id <= ?",
        [n * 7],
    )
    .unwrap();
}

#[test]
fn the_gate_query_is_the_one_entry_mjs_runs() {
    let js = include_str!("../../js/entry.mjs");
    assert!(
        js.contains(GATE_POSTS),
        "entry.mjs changed its scheduled-post check"
    );
}

/// Item: the cron gate and `publish_due` read `posts_scheduled` (migration 0024) in order,
/// never every scheduled post through `posts_by_date (status, kind, published_at)`.
#[test]
fn cron_scheduled_queries_seek_the_partial_index() {
    let c = db();
    with_scheduled(&c, 200);
    let gate = joined(&c, &format!("SELECT {GATE_POSTS}"));
    assert!(
        gate.contains("posts_scheduled (status=? AND published_at<?)"),
        "{gate}"
    );
    let due = joined(&c, DUE_POSTS_SQL);
    assert!(
        due.contains("posts_scheduled (status=? AND published_at<?)"),
        "{due}"
    );
    assert!(
        !due.contains("TEMP B-TREE"),
        "the due order is the index's: {due}"
    );
    let [redirects, cond] = publish_sql();
    for sql in [
        redirects,
        format!("SELECT {cond}"),
        PUBLISH_ONE_SQL.to_owned(),
    ] {
        let p = joined(&c, &sql);
        assert!(!p.contains("SCAN posts"), "{sql}:\n{p}");
    }
}

/// Without the index (the schema before 0024) both read every scheduled post and the due
/// query sorts them: what the migration fixes.
#[test]
fn before_0024_the_cron_queries_read_every_scheduled_post() {
    let c = db();
    c.execute_batch("DROP INDEX posts_scheduled").unwrap();
    let due = joined(&c, DUE_POSTS_SQL);
    // A seek on `status` alone (posts_by_date or posts_admin): every scheduled post.
    assert!(due.contains(" (status=?)"), "{due}");
    assert!(due.contains("TEMP B-TREE"), "{due}");
}

/// Item: the delivery prune walks the partial `webhook_deliveries_finished` index in
/// `(created_at_ms, id)` order; without the hint the planner sorts every finished row.
#[test]
fn delivery_prune_walks_the_finished_index_without_a_sort() {
    let c = db();
    let p = joined(&c, PRUNE_SQL);
    assert!(
        p.contains("webhook_deliveries_finished (created_at_ms<?)"),
        "{p}"
    );
    assert!(!p.contains("TEMP B-TREE"), "{p}");
    let unhinted = PRUNE_SQL.replace(" INDEXED BY webhook_deliveries_finished", "");
    let p = joined(&c, &unhinted);
    assert!(
        p.contains("TEMP B-TREE"),
        "the hint is what avoids the sort: {p}"
    );
}

#[test]
fn expired_sessions_and_revision_prune_use_their_indexes() {
    let c = db();
    let p = joined(&c, EXPIRED_SESSIONS_SQL);
    assert!(p.contains("sessions_expiry (expires_at<?)"), "{p}");
    assert!(!p.contains("TEMP B-TREE"), "{p}");
    let p = joined(&c, &prune_revisions_sql("?"));
    assert!(p.contains("revisions_post (post_id=?)"), "{p}");
    assert!(!p.contains("TEMP B-TREE"), "{p}");
}

fn run(c: &Connection, sql: &str, args: Vec<Value>) -> usize {
    c.execute(sql, params_from_iter(args)).unwrap()
}

fn delivery(webhook_id: i64, post: Option<i64>, payload: &str) -> PostDelivery {
    PostDelivery {
        post: post.map(PostId),
        row: NewDelivery {
            webhook_id,
            msg_id: format!("msg_{webhook_id}_{}", post.unwrap_or(0)),
            event: "post.published".into(),
            payload: payload.into(),
            created_at_ms: 77,
        },
    }
}

fn hooks(c: &Connection) {
    c.execute_batch(
        "INSERT INTO webhooks (id, url, events, secret, enabled, created_at) VALUES \
         (1, 'https://a.example/', 'post.published', 's', 1, 0), \
         (2, 'https://b.example/', 'post.published', 's', 1, 0);",
    )
    .unwrap();
}

fn queued(c: &Connection) -> Vec<(i64, String, String)> {
    let mut st = c
        .prepare("SELECT webhook_id, msg_id, payload FROM webhook_deliveries ORDER BY id")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Item: rows are queued only when the statement right before them (their write) changed a
/// row, and never for a webhook deleted since the list was read (no FK failure undoing the
/// write). Payloads are stored byte for byte, `\u` escapes and key order included.
#[test]
fn queued_rows_follow_the_write_they_ride_with() {
    let c = db();
    hooks(&c);
    let body =
        r#"{"id":"m","type":"post.published","data":{"post_id":1,"title":"Ph\u1edf \"x\""}}"#;
    let rows = [
        delivery(1, Some(1), body),
        delivery(2, Some(1), body),
        delivery(9, Some(1), body),
    ];
    let sql = queue_sql("NULL");
    let json = || vec![Value::Text(queue_json(&rows))];
    // The write matched nothing (another one moved the post on): nothing is queued.
    run(
        &c,
        "UPDATE posts SET version = version + 1 WHERE id = 1 AND version = -1",
        vec![],
    );
    assert_eq!(run(&c, &sql, json()), 0);
    // It landed: one row per webhook that still exists, the deleted one (9) skipped.
    run(
        &c,
        "UPDATE posts SET version = version + 1 WHERE id = 1",
        vec![],
    );
    assert_eq!(run(&c, &sql, json()), 2);
    let got = queued(&c);
    assert_eq!(got.iter().map(|r| r.0).collect::<Vec<_>>(), [1, 2]);
    assert!(got.iter().all(|r| r.2 == body), "{got:?}");
    let next: i64 = c
        .query_row(
            "SELECT next_at_ms FROM webhook_deliveries WHERE webhook_id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(next, 77, "due at once");
}

/// Item: a create's rows get the new post's id in the same batch (the id is unknown when the
/// payload is built), found by its unique `(lang, slug)` as the save's other statements do.
#[test]
fn a_created_post_gets_its_id_into_the_payload() {
    let c = db();
    hooks(&c);
    c.execute(
        "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, \
         author_id, title, markdown, html, created_at, updated_at) \
         VALUES ('post', 0, 'en', 'brand-new', 'published', 5, 1, 't', 'm', 'h', 5, 5)",
        [],
    )
    .unwrap();
    let id = c.last_insert_rowid();
    let body = r#"{"id":"m","data":{"post_id":0,"slug":"brand-new"}}"#;
    let rows = [delivery(1, None, body)];
    let n = run(
        &c,
        &queue_sql(NEW_POST_ID),
        vec![
            Value::Text("en".into()),
            Value::Text("brand-new".into()),
            Value::Text(queue_json(&rows)),
        ],
    );
    assert_eq!(n, 1);
    let got = queued(&c);
    assert_eq!(
        got[0].2,
        format!(r#"{{"id":"m","data":{{"post_id":{id},"slug":"brand-new"}}}}"#)
    );
}

/// Item: `publish_due` publishes the due posts still at the version read and queues each
/// one's deliveries right after its own update, in the same transaction. A post edited since
/// the read (its version moved to the very number the publish would give it) is left
/// scheduled, with none of its rows queued: the next run publishes it with a fresh payload.
#[test]
fn publish_and_queue_commit_together_and_skip_a_post_edited_since_the_read() {
    let c = db();
    hooks(&c);
    with_scheduled(&c, 2);
    let now = 1_000_000_000_i64;
    let due: Vec<DuePost> = {
        let mut st = c.prepare(DUE_POSTS_SQL).unwrap();
        st.query_map([now, 14], |r| {
            Ok(DuePost {
                id: PostId(r.get(0)?),
                version: r.get(1)?,
                lang: r.get(2)?,
                slug: r.get(3)?,
                title: r.get(4)?,
                published_at: r.get(5)?,
                updated_at: r.get(6)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    assert_eq!(due.iter().map(|d| d.id.0).collect::<Vec<_>>(), [7, 14]);
    // Post 14 is edited after the read, and stays scheduled.
    run(
        &c,
        "UPDATE posts SET version = version + 1 WHERE id = 14",
        vec![],
    );
    let picked = picked_json(&due);
    let args = || vec![Value::Text(picked.clone()), Value::Integer(now)];
    let [redirects, _] = publish_sql();
    let tx = c.unchecked_transaction().unwrap();
    run(&tx, &redirects, args());
    let mut published = Vec::new();
    for d in &due {
        let n = run(
            &tx,
            PUBLISH_ONE_SQL,
            vec![
                Value::Integer(d.id.0),
                Value::Integer(d.version),
                Value::Integer(now),
            ],
        );
        if n > 0 {
            published.push(d.id.0);
        }
        let rows = [delivery(1, Some(d.id.0), "{}")];
        run(
            &tx,
            &queue_sql("NULL"),
            vec![Value::Text(queue_json(&rows))],
        );
    }
    tx.commit().unwrap();
    assert_eq!(published, [7]);
    let status: String = c
        .query_row("SELECT status FROM posts WHERE id = 14", [], |r| r.get(0))
        .unwrap();
    assert_eq!(status, "scheduled");
    assert_eq!(
        queued(&c).iter().map(|r| r.1.clone()).collect::<Vec<_>>(),
        ["msg_1_7"],
        "only the published post's row"
    );
}

/// Item: a save keeps the newest [`KEEP_REVISIONS`] of its post and deletes the rest.
#[test]
fn revision_prune_keeps_the_newest() {
    let c = db();
    c.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60) \
         INSERT INTO revisions (post_id, author_id, title, markdown, created_at) \
         SELECT 1, 1, 't' || i, 'm', i FROM n; \
         INSERT INTO revisions (post_id, author_id, title, markdown, created_at) \
         VALUES (2, 1, 'other', 'm', 1);",
    )
    .unwrap();
    let n = run(
        &c,
        &prune_revisions_sql("?"),
        vec![
            Value::Integer(1),
            Value::Integer(1),
            Value::Integer(KEEP_REVISIONS),
        ],
    );
    assert_eq!(n, 10);
    let (count, oldest): (i64, i64) = c
        .query_row(
            "SELECT count(*), min(created_at) FROM revisions WHERE post_id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((count, oldest), (KEEP_REVISIONS, 11));
    let other: i64 = c
        .query_row(
            "SELECT count(*) FROM revisions WHERE post_id = 2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(other, 1, "another post's revisions stay");
}
