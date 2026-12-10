//! Outgoing webhooks (`webhooks`).

use plumblog_model::Result;

/// Most webhooks a site keeps. One event queues a delivery per webhook, and a normal cron run
/// sends at most 15 (the Worker's `webhooks::delivery_limit`, a test there ties the two), so
/// with this many an event reaches every receiver in the next run even when the sends after
/// the response were skipped. Far more than a blog notifies.
pub const MAX_WEBHOOKS: usize = 15;

/// A row of `webhooks`. `secret` is readable by design: deliveries are signed with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Webhook {
    pub id: i64,
    pub url: String,
    /// Comma-separated event codes.
    pub events: String,
    pub secret: String,
    pub enabled: bool,
    pub created_at: i64,
    /// Id of the newest pending comment this webhook was told about (comment phase C5), 0 when
    /// none. Moved only by [`WebhookStore::enqueue_comment_notices`]; [`WebhookStore::update_webhook`]
    /// leaves it alone, so an edit from a stale copy cannot make a comment announced twice.
    pub comment_cursor: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWebhook {
    pub url: String,
    pub events: String,
    pub secret: String,
    pub enabled: bool,
    pub created_at: i64,
    /// Where the webhook starts hearing about waiting comments (see `Webhook::comment_cursor`).
    pub comment_cursor: i64,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait WebhookStore {
    /// `WebhookLimit` when [`MAX_WEBHOOKS`] exist already, checked in the same write, so two
    /// creates at once cannot pass it together.
    async fn create_webhook(&self, webhook: NewWebhook) -> Result<i64>;
    /// Ordered by id.
    async fn list_webhooks(&self) -> Result<Vec<Webhook>>;
    /// Like [`Self::list_webhooks`], each with its newest delivery (highest id) if any, in one
    /// read of at most one delivery row per webhook; never the payload.
    async fn list_webhooks_with_last_delivery(
        &self,
    ) -> Result<Vec<(Webhook, Option<LastDelivery>)>>;
    /// Writes every field except `id` and `created_at`; `comment_cursor` only ever rises (the
    /// larger of the stored and given value), so a stale copy cannot take it back. `NotFound`.
    async fn update_webhook(&self, webhook: &Webhook) -> Result<()>;
    /// Replaces only the (sealed) secret, in one write, and returns the row as written, so a
    /// rotation needs no read after it and cannot undo a concurrent enable or disable.
    /// `NotFound`.
    async fn set_webhook_secret(&self, id: i64, secret: &str) -> Result<Webhook>;
    /// `NotFound`.
    async fn delete_webhook(&self, id: i64) -> Result<()>;
    /// Queues each notice and moves its webhook's cursor from `from` to `to`, all or nothing: if
    /// any write fails, no delivery is queued and no cursor moves. A notice whose webhook is
    /// gone, or no longer holds `from` (another run moved it first), queues nothing and moves
    /// nothing. Returns how many notices were queued.
    async fn enqueue_comment_notices(&self, notices: &[CommentNotice]) -> Result<u64>;
}

/// One webhook's comment notice (comments phase C5): the delivery to queue and the cursor move
/// that goes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentNotice {
    pub delivery: NewDelivery,
    /// The webhook's `comment_cursor` the notice was built from.
    pub from: i64,
    /// The newest comment id the notice covers: the cursor after it.
    pub to: i64,
}

/// Where a delivery stands, derived from its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryState {
    /// Queued, no attempt started.
    Waiting,
    /// Attempted and due (or leased) again.
    Retrying,
    Delivered,
    /// Given up.
    Failed,
}

impl DeliveryState {
    /// The code the API and admin use.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Retrying => "retrying",
            Self::Delivered => "delivered",
            Self::Failed => "failed",
        }
    }
}

/// The newest delivery of a webhook: the row without its payload and message id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastDelivery {
    pub event: String,
    pub created_at_ms: i64,
    pub attempts: i64,
    pub next_at_ms: Option<i64>,
    pub last_status: Option<i64>,
    pub last_error: Option<String>,
}

impl LastDelivery {
    #[must_use]
    pub fn state(&self) -> DeliveryState {
        if self.attempts == 0 {
            DeliveryState::Waiting
        } else if self.next_at_ms.is_some() {
            DeliveryState::Retrying
        } else if self.last_error.is_some() {
            DeliveryState::Failed
        } else {
            DeliveryState::Delivered
        }
    }
}

/// A delivery to queue (`webhook_deliveries`): due at once (`next_at_ms = created_at_ms`),
/// no attempts yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDelivery {
    pub webhook_id: i64,
    /// The `webhook-id` header, the same on every retry so receivers can drop duplicates.
    pub msg_id: String,
    /// Webhook event code.
    pub event: String,
    /// The exact JSON body; retries sign these same bytes.
    pub payload: String,
    pub created_at_ms: i64,
}

/// A row of `webhook_deliveries`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub id: i64,
    pub webhook_id: i64,
    pub msg_id: String,
    pub event: String,
    pub payload: String,
    /// Attempts started, counting one that is in flight.
    pub attempts: i64,
    /// `None` once finished (delivered or given up).
    pub next_at_ms: Option<i64>,
    pub last_status: Option<i64>,
    pub last_error: Option<String>,
    pub created_at_ms: i64,
}

/// What one attempt left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptResult {
    /// When to try again; `None` finishes the delivery.
    pub next_at_ms: Option<i64>,
    pub last_status: Option<i64>,
    pub last_error: Option<String>,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait DeliveryStore {
    /// Queues all of `rows` in one write and returns their ids in order. `InvalidInput` if a
    /// webhook does not exist (then nothing is queued).
    async fn add_deliveries(&self, rows: &[NewDelivery]) -> Result<Vec<i64>>;
    /// Claims up to `limit` due rows (`next_at_ms <= now_ms`), earliest due first
    /// (`next_at_ms`, id), in one atomic write: each gets `attempts + 1` and
    /// `next_at_ms = lease_until_ms`, so a concurrent claim cannot take it again, and a run
    /// that dies mid-send leaves it to be retried once the lease ends. Returns the claimed
    /// rows as written, ordered by id.
    async fn claim_deliveries(
        &self,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> Result<Vec<Delivery>>;
    /// Records the outcome of attempt number `attempt`. `NotFound` if the row is gone (its
    /// webhook was deleted); `Conflict` if `attempts` is no longer `attempt` (a later claim
    /// took it after the lease ran out), and then nothing is written.
    async fn finish_attempt(&self, id: i64, attempt: i64, result: &AttemptResult) -> Result<()>;
    /// One webhook's deliveries, newest first (id DESC).
    async fn list_deliveries(&self, webhook_id: i64, limit: u32) -> Result<Vec<Delivery>>;
    /// Deletes at most `limit` finished rows created before `created_before_ms`, oldest
    /// first (`created_at_ms`, id); returns how many went. Pending rows are never pruned.
    async fn prune_deliveries(&self, created_before_ms: i64, limit: u32) -> Result<u64>;
}

#[cfg(test)]
mod tests {
    use super::{DeliveryState, LastDelivery};

    fn row(attempts: i64, next: Option<i64>, error: Option<&str>) -> LastDelivery {
        LastDelivery {
            event: "post.published".into(),
            created_at_ms: 1,
            attempts,
            next_at_ms: next,
            last_status: None,
            last_error: error.map(str::to_owned),
        }
    }

    #[test]
    fn state_follows_the_row() {
        use DeliveryState::{Delivered, Failed, Retrying, Waiting};
        assert_eq!(row(0, Some(1), None).state(), Waiting);
        assert_eq!(row(1, Some(9), Some("status")).state(), Retrying);
        assert_eq!(row(2, Some(9), None).state(), Retrying, "leased, in flight");
        assert_eq!(row(1, None, None).state(), Delivered);
        assert_eq!(row(3, None, Some("status")).state(), Failed);
    }

    /// The admin's generated state list (`shape::DELIVERY_STATES`) is this enum.
    #[test]
    fn shape_list_matches_the_enum() {
        use DeliveryState::{Delivered, Failed, Retrying, Waiting};
        let codes: Vec<_> = [Waiting, Retrying, Delivered, Failed]
            .iter()
            .map(|s| s.as_str())
            .collect();
        assert_eq!(plumblog_model::shape::DELIVERY_STATES, codes);
    }
}
