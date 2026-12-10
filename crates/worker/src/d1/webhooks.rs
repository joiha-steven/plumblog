use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{
    AttemptResult, CommentNotice, Delivery, DeliveryStore, LastDelivery, MAX_WEBHOOKS, NewDelivery,
    NewWebhook, Webhook, WebhookStore,
};
use worker::wasm_bindgen::JsValue;

use super::{D1Store, Row, Stmt, bound, flag, int, limit, not_found, opt_int, opt_text, text};

/// A delivery queued in the same batch as the post write that causes it, so the change and
/// its event commit together or not at all (a Worker killed between two batches would
/// otherwise lose the event, or send one for a change that never landed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostDelivery {
    /// The post the event is about; `None`: the post this batch inserts, whose id the
    /// payload gets from the insert.
    pub post: Option<plumblog_model::PostId>,
    pub row: NewDelivery,
}

/// The statement that queues `rows` inside a post write's batch. It must come right after
/// the statement that writes the post: it queues only when that statement changed exactly one
/// row (`changes() = 1`, the write landed), so a write that matched nothing (the post moved
/// on since it was read) queues nothing, even when another write left the post looking the
/// same. One statement whatever the count: the rows travel as one JSON parameter. A webhook
/// deleted since its rows were built gets none (instead of failing the FK, which would undo
/// the post write too). `new_post`: SQL for the id of the post this batch inserts, with its
/// parameters, for rows with `post: None`. `None` when there is nothing to queue.
pub(super) fn queue_stmt(
    store: &D1Store,
    rows: &[PostDelivery],
    new_post: Option<(&str, &[JsValue])>,
) -> Result<Option<Stmt>> {
    if rows.is_empty() {
        return Ok(None);
    }
    let (id_sql, id_params) = new_post.unwrap_or(("NULL", &[]));
    let mut params = id_params.to_vec();
    params.push(text(&queue_json(rows)));
    store
        .stmt("queue_deliveries", &queue_sql(id_sql), &params)
        .map(Some)
}

/// The one JSON parameter of [`queue_sql`]: `[{w, m, e, b, t, new}]`.
pub(super) fn queue_json(rows: &[PostDelivery]) -> String {
    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|d| {
            serde_json::json!({
                "w": d.row.webhook_id,
                "m": d.row.msg_id,
                "e": d.row.event,
                "b": d.row.payload,
                "t": d.row.created_at_ms,
                "new": d.post.is_none(),
            })
        })
        .collect();
    serde_json::Value::Array(items).to_string()
}

/// [`queue_stmt`]'s SQL: `id_sql`'s parameters, then [`queue_json`]. A row about the
/// inserted post (`new`) has the placeholder `post_id` the caller built it with, set here
/// once the id exists; other payloads are stored byte for byte. `changes()` is read before
/// this statement changes anything: it is still the count of the statement before it.
pub(super) fn queue_sql(id_sql: &str) -> String {
    format!(
        "INSERT INTO webhook_deliveries \
         (webhook_id, msg_id, event, payload, attempts, next_at_ms, created_at_ms) \
         SELECT json_extract(j.value, '$.w'), json_extract(j.value, '$.m'), \
         json_extract(j.value, '$.e'), \
         CASE WHEN json_extract(j.value, '$.new') \
         THEN json_set(json_extract(j.value, '$.b'), '$.data.post_id', {id_sql}) \
         ELSE json_extract(j.value, '$.b') END, \
         0, json_extract(j.value, '$.t'), json_extract(j.value, '$.t') \
         FROM json_each(?) j \
         WHERE changes() = 1 \
         AND EXISTS (SELECT 1 FROM webhooks WHERE id = json_extract(j.value, '$.w'))"
    )
}

const WEBHOOK_COLUMNS: &str = "id, url, events, secret, enabled, created_at, comment_cursor";

fn read_webhook(r: &mut Row) -> Result<Webhook> {
    Ok(Webhook {
        id: r.int()?,
        url: r.text()?,
        events: r.text()?,
        secret: r.text()?,
        enabled: r.flag()?,
        created_at: r.int()?,
        comment_cursor: r.int()?,
    })
}

impl WebhookStore for D1Store {
    async fn create_webhook(&self, w: NewWebhook) -> Result<i64> {
        let s = self.stmt(
            "create_webhook",
            // One statement, so the count and the insert cannot be split by another create.
            "INSERT INTO webhooks (url, events, secret, enabled, created_at, comment_cursor) \
             SELECT ?, ?, ?, ?, ?, ? WHERE (SELECT count(*) FROM webhooks) < ?",
            &[
                text(&w.url),
                text(&w.events),
                text(&w.secret),
                flag(w.enabled),
                int(w.created_at)?,
                int(w.comment_cursor)?,
                bound(i64::try_from(MAX_WEBHOOKS).unwrap_or(i64::MAX)),
            ],
        )?;
        let r = self.exec(s).await?;
        if Self::changes("create_webhook", &r)? == 0 {
            return Err(Error::new(
                ErrorCode::WebhookLimit,
                format!("the site already has {MAX_WEBHOOKS} webhooks"),
            ));
        }
        Self::last_row_id("create_webhook", &r)
    }

    // 1 query.
    async fn list_webhooks(&self) -> Result<Vec<Webhook>> {
        let s = self.stmt(
            "list_webhooks",
            &format!("SELECT {WEBHOOK_COLUMNS} FROM webhooks ORDER BY id"),
            &[],
        )?;
        self.rows(s).await?.iter_mut().map(read_webhook).collect()
    }

    // 1 query. The correlated subquery walks `webhook_deliveries_webhook (webhook_id, id)` from
    // the end: one index entry and one row per webhook, however many deliveries it has.
    async fn list_webhooks_with_last_delivery(
        &self,
    ) -> Result<Vec<(Webhook, Option<LastDelivery>)>> {
        let s = self.stmt(
            "list_webhooks_with_last_delivery",
            &last_delivery_sql(),
            &[],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                let w = Webhook {
                    id: r.int()?,
                    url: r.text()?,
                    events: r.text()?,
                    secret: r.text()?,
                    enabled: r.flag()?,
                    created_at: r.int()?,
                    comment_cursor: r.int()?,
                };
                // A LEFT JOIN with no delivery gives NULL in every `d.` column.
                let event = r.opt_text()?;
                let (created, attempts) = (r.opt_int()?, r.opt_int()?);
                let (next_at_ms, last_status, last_error) =
                    (r.opt_int()?, r.opt_int()?, r.opt_text()?);
                let last = match (event, created, attempts) {
                    (Some(event), Some(created_at_ms), Some(attempts)) => Some(LastDelivery {
                        event,
                        created_at_ms,
                        attempts,
                        next_at_ms,
                        last_status,
                        last_error,
                    }),
                    _ => None,
                };
                Ok((w, last))
            })
            .collect()
    }

    async fn update_webhook(&self, w: &Webhook) -> Result<()> {
        let s = self.stmt(
            "update_webhook",
            "UPDATE webhooks SET url = ?, events = ?, secret = ?, enabled = ?, \
             comment_cursor = max(comment_cursor, ?) WHERE id = ?",
            &[
                text(&w.url),
                text(&w.events),
                text(&w.secret),
                flag(w.enabled),
                int(w.comment_cursor)?,
                bound(w.id),
            ],
        )?;
        let r = self.exec(s).await?;
        if Self::changes("update_webhook", &r)? == 0 {
            return Err(not_found("webhook", w.id));
        }
        Ok(())
    }

    // 1 query: the row comes back from the write (no row means no change, so not found).
    async fn set_webhook_secret(&self, id: i64, secret: &str) -> Result<Webhook> {
        let s = self.stmt(
            "set_webhook_secret",
            &format!("UPDATE webhooks SET secret = ? WHERE id = ? RETURNING {WEBHOOK_COLUMNS}"),
            &[text(secret), bound(id)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_webhook(&mut r),
            None => Err(not_found("webhook", id)),
        }
    }

    // 1 batch: per notice, the delivery insert then the cursor move, both only while the webhook
    // still holds `from`. D1 runs a batch as one transaction, so a failing statement rolls all
    // of it back: a notice is queued with its cursor move, or neither happens.
    async fn enqueue_comment_notices(&self, notices: &[CommentNotice]) -> Result<u64> {
        if notices.is_empty() {
            return Ok(0);
        }
        let mut stmts = Vec::with_capacity(notices.len() * 2);
        for n in notices {
            let d = &n.delivery;
            stmts.push(self.stmt(
                "add_comment_notice",
                "INSERT INTO webhook_deliveries \
                 (webhook_id, msg_id, event, payload, attempts, next_at_ms, created_at_ms) \
                 SELECT ?1, ?2, ?3, ?4, 0, ?5, ?5 \
                 WHERE EXISTS (SELECT 1 FROM webhooks WHERE id = ?1 AND comment_cursor = ?6)",
                &[
                    int(d.webhook_id)?,
                    text(&d.msg_id),
                    text(&d.event),
                    text(&d.payload),
                    int(d.created_at_ms)?,
                    int(n.from)?,
                ],
            )?);
            stmts.push(self.stmt(
                "move_comment_cursor",
                "UPDATE webhooks SET comment_cursor = ?1 WHERE id = ?2 AND comment_cursor = ?3",
                &[int(n.to)?, int(d.webhook_id)?, int(n.from)?],
            )?);
        }
        let results = self.batch("enqueue_comment_notices", stmts).await?;
        let mut queued = 0;
        for pair in results.chunks(2) {
            queued += Self::changes("add_comment_notice", &pair[0])?;
        }
        Ok(queued)
    }

    async fn delete_webhook(&self, id: i64) -> Result<()> {
        let s = self.stmt(
            "delete_webhook",
            "DELETE FROM webhooks WHERE id = ?",
            &[bound(id)],
        )?;
        let r = self.exec(s).await?;
        if Self::changes("delete_webhook", &r)? == 0 {
            return Err(not_found("webhook", id));
        }
        Ok(())
    }
}

/// The list with each webhook's newest delivery; the selftest runs it to read `rows_read`.
pub(super) fn last_delivery_sql() -> String {
    "SELECT w.id, w.url, w.events, w.secret, w.enabled, w.created_at, w.comment_cursor, \
     d.event, d.created_at_ms, d.attempts, d.next_at_ms, d.last_status, d.last_error \
     FROM webhooks w LEFT JOIN webhook_deliveries d ON d.id = \
     (SELECT id FROM webhook_deliveries WHERE webhook_id = w.id ORDER BY id DESC LIMIT 1) \
     ORDER BY w.id"
        .to_owned()
}

/// The prune's delete. `INDEXED BY`: with no ANALYZE (D1 has none) the planner reads
/// `next_at_ms IS NULL` as an equality on `webhook_deliveries_due` and sorts every finished
/// row in a temp B-tree to find the oldest; the partial `webhook_deliveries_finished`
/// index holds exactly those rows in `(created_at_ms, id)` order, so it walks `n` entries.
pub(super) const PRUNE_SQL: &str = "DELETE FROM webhook_deliveries WHERE id IN (SELECT id \
     FROM webhook_deliveries INDEXED BY webhook_deliveries_finished \
     WHERE next_at_ms IS NULL AND created_at_ms < ? ORDER BY created_at_ms, id LIMIT ?)";

const DELIVERY_COLUMNS: &str = "id, webhook_id, msg_id, event, payload, attempts, next_at_ms, \
     last_status, last_error, created_at_ms";

fn read_delivery(r: &mut Row) -> Result<Delivery> {
    Ok(Delivery {
        id: r.int()?,
        webhook_id: r.int()?,
        msg_id: r.text()?,
        event: r.text()?,
        payload: r.text()?,
        attempts: r.int()?,
        next_at_ms: r.opt_int()?,
        last_status: r.opt_int()?,
        last_error: r.opt_text()?,
        created_at_ms: r.int()?,
    })
}

impl DeliveryStore for D1Store {
    // 1 batch; a missing webhook fails the FK: InvalidInput, nothing queued.
    async fn add_deliveries(&self, rows: &[NewDelivery]) -> Result<Vec<i64>> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmts = Vec::with_capacity(rows.len());
        for d in rows {
            stmts.push(self.stmt(
                "add_delivery",
                "INSERT INTO webhook_deliveries \
                 (webhook_id, msg_id, event, payload, attempts, next_at_ms, created_at_ms) \
                 VALUES (?, ?, ?, ?, 0, ?, ?)",
                &[
                    int(d.webhook_id)?,
                    text(&d.msg_id),
                    text(&d.event),
                    text(&d.payload),
                    int(d.created_at_ms)?,
                    int(d.created_at_ms)?,
                ],
            )?);
        }
        let results = self.batch("add_deliveries", stmts).await?;
        results
            .iter()
            .map(|r| Self::last_row_id("add_delivery", r))
            .collect()
    }

    // 1 query. One UPDATE picks and leases the rows, so two runs never claim the same row.
    async fn claim_deliveries(
        &self,
        now_ms: i64,
        lease_until_ms: i64,
        n: u32,
    ) -> Result<Vec<Delivery>> {
        let s = self.stmt(
            "claim_deliveries",
            &format!(
                "UPDATE webhook_deliveries SET attempts = attempts + 1, next_at_ms = ?1 \
                 WHERE id IN (SELECT id FROM webhook_deliveries WHERE next_at_ms <= ?2 \
                 ORDER BY next_at_ms, id LIMIT ?3) RETURNING {DELIVERY_COLUMNS}"
            ),
            &[int(lease_until_ms)?, bound(now_ms), limit(n)],
        )?;
        let mut out: Vec<Delivery> = self
            .rows(s)
            .await?
            .iter_mut()
            .map(read_delivery)
            .collect::<Result<_>>()?;
        // RETURNING order is unspecified in SQLite.
        out.sort_unstable_by_key(|d| d.id);
        Ok(out)
    }

    // 1 query; 1 more only when nothing was written, to say why.
    async fn finish_attempt(&self, id: i64, attempt: i64, r: &AttemptResult) -> Result<()> {
        let s = self.stmt(
            "finish_attempt",
            "UPDATE webhook_deliveries SET next_at_ms = ?, last_status = ?, last_error = ? \
             WHERE id = ? AND attempts = ?",
            &[
                opt_int(r.next_at_ms)?,
                opt_int(r.last_status)?,
                opt_text(r.last_error.as_deref()),
                bound(id),
                bound(attempt),
            ],
        )?;
        let res = self.exec(s).await?;
        if Self::changes("finish_attempt", &res)? > 0 {
            return Ok(());
        }
        let s = self.stmt(
            "finish_attempt_why",
            "SELECT attempts FROM webhook_deliveries WHERE id = ?",
            &[bound(id)],
        )?;
        match self.row(s).await? {
            None => Err(not_found("delivery", id)),
            Some(mut row) => Err(Error::new(
                ErrorCode::Conflict,
                format!("delivery {id} is at attempt {}, not {attempt}", row.int()?),
            )),
        }
    }

    // 1 query.
    async fn list_deliveries(&self, webhook_id: i64, n: u32) -> Result<Vec<Delivery>> {
        let s = self.stmt(
            "list_deliveries",
            &format!(
                "SELECT {DELIVERY_COLUMNS} FROM webhook_deliveries WHERE webhook_id = ? \
                 ORDER BY id DESC LIMIT ?"
            ),
            &[bound(webhook_id), limit(n)],
        )?;
        self.rows(s).await?.iter_mut().map(read_delivery).collect()
    }

    // 1 query. Oldest first, so a run cut short by `limit` continues next time.
    async fn prune_deliveries(&self, created_before_ms: i64, n: u32) -> Result<u64> {
        let s = self.stmt(
            "prune_deliveries",
            PRUNE_SQL,
            &[bound(created_before_ms), JsValue::from(n)],
        )?;
        let r = self.exec(s).await?;
        Self::changes("prune_deliveries", &r)
    }
}
