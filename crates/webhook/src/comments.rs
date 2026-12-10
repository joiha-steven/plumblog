//! The owner notice for comments waiting for review (comments phase C5): one `comment.pending`
//! delivery per subscribed webhook per cron run, summing up what is new since that webhook's
//! cursor. Pure: the Worker reads the comments, this builds the bodies and the cursor moves.

use plumblog_model::Result;
use plumblog_store::{CommentNotice, NewDelivery, Webhook};
use serde_json::{Value, json};

use crate::deliver::msg_id;
use crate::payload::rfc3339;
use crate::{WebhookCrypto, WebhookEvent, wants};

/// Comments one notice describes by name; the rest are only counted (`more`).
pub const NOTICE_ITEMS: usize = 5;
/// Most pending comments one run reads. Past it the rest wait for the next run's notice.
pub const NOTICE_WINDOW: u32 = 100;

/// One pending comment as a notice shows it. Everything is already plain text and capped:
/// `excerpt` comes from `plumblog_comments::excerpt`, the only place that strips and cuts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingItem {
    pub id: i64,
    /// The reader's display name, as plain text.
    pub name: String,
    pub excerpt: String,
    pub post_title: String,
    pub post_url: String,
}

/// The notices to queue: one for each enabled webhook subscribed to `comment.pending` that has
/// comments above its cursor in `items` (lowest id first). `waiting` is every pending comment
/// and `review_url` the admin's comment queue. Nothing is sent for a webhook with nothing new,
/// so a quiet site, or one nobody subscribed on, makes no notice.
///
/// # Errors
/// The RNG's error; then nothing is returned (no cursor moves).
pub fn plan<C: WebhookCrypto>(
    webhooks: &[Webhook],
    items: &[PendingItem],
    waiting: u32,
    review_url: &str,
    crypto: &C,
    now_ms: i64,
) -> Result<Vec<CommentNotice>> {
    let mut notices = Vec::new();
    for w in webhooks
        .iter()
        .filter(|w| wants(w, WebhookEvent::CommentPending))
    {
        let new: Vec<&PendingItem> = items.iter().filter(|i| i.id > w.comment_cursor).collect();
        let Some(last) = new.last() else { continue };
        let id = msg_id(crypto)?;
        notices.push(CommentNotice {
            delivery: NewDelivery {
                webhook_id: w.id,
                payload: body(&id, &new, waiting, review_url, now_ms),
                msg_id: id,
                event: WebhookEvent::CommentPending.as_str().to_owned(),
                created_at_ms: now_ms,
            },
            from: w.comment_cursor,
            to: last.id,
        });
    }
    Ok(notices)
}

/// The exact bytes to store and sign (Standard Webhooks shape, like the post events). `count` is
/// what is new for this webhook, `more` how many of them are not listed, `waiting` everything
/// pending. No comment text beyond the excerpt, and no email, address or browser key, is ever
/// in it.
fn body(id: &str, new: &[&PendingItem], waiting: u32, review_url: &str, now_ms: i64) -> String {
    let items: Vec<Value> = new
        .iter()
        .take(NOTICE_ITEMS)
        .map(|i| {
            json!({
                "comment_id": i.id,
                "author": i.name,
                "excerpt": i.excerpt,
                "post": { "title": i.post_title, "url": i.post_url },
            })
        })
        .collect();
    json!({
        "id": id,
        "type": WebhookEvent::CommentPending.as_str(),
        "created_at": rfc3339(now_ms),
        "data": {
            "count": new.len(),
            "more": new.len().saturating_sub(NOTICE_ITEMS),
            "waiting": waiting,
            "review_url": review_url,
            "items": items,
        },
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::{NOTICE_ITEMS, PendingItem, plan};
    use crate::tests::FakeCrypto;
    use plumblog_store::Webhook;
    use serde_json::Value;

    fn hook(id: i64, events: &str, enabled: bool, cursor: i64) -> Webhook {
        Webhook {
            id,
            url: "https://hooks.example.com/in".into(),
            events: events.into(),
            secret: String::new(),
            enabled,
            created_at: 0,
            comment_cursor: cursor,
        }
    }

    fn item(id: i64) -> PendingItem {
        PendingItem {
            id,
            name: format!("Reader {id}"),
            excerpt: format!("Comment {id}"),
            post_title: "Hello".into(),
            post_url: "https://blog.example/hello".into(),
        }
    }

    fn items(ids: std::ops::RangeInclusive<i64>) -> Vec<PendingItem> {
        ids.map(item).collect()
    }

    fn json(n: &plumblog_store::CommentNotice) -> Value {
        serde_json::from_str(&n.delivery.payload).unwrap()
    }

    const T: i64 = 1_764_230_400_000;

    #[test]
    fn one_new_comment_makes_one_notice_and_moves_the_cursor_to_it() {
        let hooks = [hook(1, "comment.pending", true, 0)];
        let out = plan(
            &hooks,
            &items(7..=7),
            3,
            "https://blog.example/admin/comments",
            &FakeCrypto::default(),
            T,
        )
        .unwrap();
        assert_eq!(out.len(), 1);
        let n = &out[0];
        assert_eq!((n.delivery.webhook_id, n.from, n.to), (1, 0, 7));
        assert_eq!(n.delivery.event, "comment.pending");
        assert_eq!(n.delivery.created_at_ms, T);
        let v = json(n);
        assert_eq!(v["type"], "comment.pending");
        assert_eq!(v["id"], n.delivery.msg_id.as_str());
        assert_eq!(v["created_at"], "2025-11-27T08:00:00.000Z");
        assert_eq!(v["data"]["count"], 1);
        assert_eq!(v["data"]["more"], 0);
        assert_eq!(v["data"]["waiting"], 3);
        assert_eq!(
            v["data"]["review_url"],
            "https://blog.example/admin/comments"
        );
        assert_eq!(v["data"]["items"][0]["comment_id"], 7);
        assert_eq!(v["data"]["items"][0]["author"], "Reader 7");
        assert_eq!(v["data"]["items"][0]["excerpt"], "Comment 7");
        assert_eq!(v["data"]["items"][0]["post"]["title"], "Hello");
    }

    /// A burst is one message: the first few by name, the rest counted, the cursor past all of them.
    #[test]
    fn thirty_comments_are_one_notice_with_five_items_and_the_count() {
        let hooks = [hook(1, "comment.pending", true, 0)];
        let out = plan(&hooks, &items(1..=30), 30, "u", &FakeCrypto::default(), T).unwrap();
        assert_eq!(out.len(), 1);
        let v = json(&out[0]);
        assert_eq!(v["data"]["count"], 30);
        assert_eq!(v["data"]["more"], 30 - NOTICE_ITEMS);
        assert_eq!(v["data"]["items"].as_array().unwrap().len(), NOTICE_ITEMS);
        assert_eq!(v["data"]["items"][0]["comment_id"], 1);
        assert_eq!(v["data"]["items"][4]["comment_id"], 5);
        assert_eq!(out[0].to, 30);
    }

    #[test]
    fn only_comments_above_the_cursor_count_and_none_new_means_no_notice() {
        let hooks = [hook(1, "comment.pending", true, 10)];
        let out = plan(&hooks, &items(5..=12), 8, "u", &FakeCrypto::default(), T).unwrap();
        let v = json(&out[0]);
        assert_eq!((out[0].from, out[0].to), (10, 12));
        assert_eq!(v["data"]["count"], 2);
        assert_eq!(v["data"]["items"][0]["comment_id"], 11);
        assert!(
            plan(&hooks, &items(5..=10), 6, "u", &FakeCrypto::default(), T)
                .unwrap()
                .is_empty()
        );
        assert!(
            plan(&hooks, &[], 0, "u", &FakeCrypto::default(), T)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn only_enabled_subscribed_webhooks_get_a_notice() {
        let hooks = [
            hook(1, "post.published", true, 0),
            hook(2, "comment.pending", false, 0),
            hook(3, "post.published, comment.pending", true, 0),
            hook(4, "comment.pending,future.event", true, 0),
        ];
        let out = plan(&hooks, &items(1..=2), 2, "u", &FakeCrypto::default(), T).unwrap();
        let ids: Vec<i64> = out.iter().map(|n| n.delivery.webhook_id).collect();
        assert_eq!(ids, [3, 4]);
    }

    #[test]
    fn each_webhook_has_its_own_cursor_and_message_id() {
        let hooks = [
            hook(1, "comment.pending", true, 0),
            hook(2, "comment.pending", true, 2),
        ];
        let out = plan(&hooks, &items(1..=3), 3, "u", &FakeCrypto::default(), T).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(json(&out[0])["data"]["count"], 3);
        assert_eq!(json(&out[1])["data"]["count"], 1);
        assert_eq!((out[1].from, out[1].to), (2, 3));
        assert_ne!(out[0].delivery.msg_id, out[1].delivery.msg_id);
    }

    /// The body is a contract with receivers: these keys, in this order, and no field that could
    /// carry more than the excerpt (the comment text, an email, an address, a browser key).
    #[test]
    fn the_body_keys_are_pinned_and_hold_nothing_private() {
        let hooks = [hook(1, "comment.pending", true, 0)];
        let out = plan(&hooks, &items(1..=1), 1, "u", &FakeCrypto::default(), T).unwrap();
        let v = json(&out[0]);
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&v), ["created_at", "data", "id", "type"]);
        assert_eq!(
            keys(&v["data"]),
            ["count", "items", "more", "review_url", "waiting"]
        );
        assert_eq!(
            keys(&v["data"]["items"][0]),
            ["author", "comment_id", "excerpt", "post"]
        );
        assert_eq!(keys(&v["data"]["items"][0]["post"]), ["title", "url"]);
    }
}
