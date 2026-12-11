//! Webhook events for comments that became visible (comments phase C7): `comment.approved` for
//! every one, and `comment.replied` besides for a reply, naming the comment it answers. Pure:
//! the Worker reads the rows a trigger left (`comment_events`), this builds the deliveries.
//! Only the cron queues them, never the reader's request, and nothing here carries an email,
//! an address or a browser key: the author's name and a short plain-text excerpt only.

use plumblog_model::Result;
use plumblog_store::{NewDelivery, Webhook};
use serde_json::{Value, json};

use crate::deliver::msg_id;
use crate::payload::rfc3339;
use crate::{WebhookCrypto, WebhookEvent, wants};

/// Most events one cron run turns into deliveries. Each is up to two per webhook, all queued in
/// one batch, so the window bounds the batch; the rest go in the next run.
pub const EVENTS_WINDOW: u32 = 10;

/// The comment an approved reply answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepliedTo {
    pub comment_id: i64,
    /// Its author's display name, plain text.
    pub author: String,
}

/// One comment that became visible. Text is already plain and capped (`plumblog_comments::excerpt`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovedItem {
    pub comment_id: i64,
    pub author: String,
    pub excerpt: String,
    pub post_title: String,
    pub post_url: String,
    /// Set when the comment is a reply.
    pub replied_to: Option<RepliedTo>,
    /// When it became visible (unix ms).
    pub approved_at_ms: i64,
}

/// The deliveries to queue: for each item, one `comment.approved` to every webhook subscribed to
/// it, and for a reply one `comment.replied` to every webhook subscribed to that.
///
/// # Errors
/// The RNG's error; then nothing is returned and nothing is queued.
pub fn plan<C: WebhookCrypto>(
    webhooks: &[Webhook],
    items: &[ApprovedItem],
    crypto: &C,
    now_ms: i64,
) -> Result<Vec<NewDelivery>> {
    let mut out = Vec::new();
    for item in items {
        for w in webhooks {
            for event in [WebhookEvent::CommentApproved, WebhookEvent::CommentReplied] {
                if !wants(w, event)
                    || (event == WebhookEvent::CommentReplied && item.replied_to.is_none())
                {
                    continue;
                }
                let id = msg_id(crypto)?;
                out.push(NewDelivery {
                    webhook_id: w.id,
                    payload: body(&id, event, item, now_ms),
                    msg_id: id,
                    event: event.as_str().to_owned(),
                    created_at_ms: now_ms,
                });
            }
        }
    }
    Ok(out)
}

/// The exact bytes to store and sign (Standard Webhooks shape, like the other events). `url`
/// is the comment's own link on its post page; `reply_to` is present on a reply (both events).
fn body(id: &str, event: WebhookEvent, i: &ApprovedItem, now_ms: i64) -> String {
    let mut comment = json!({
        "id": i.comment_id,
        "author": i.author,
        "excerpt": i.excerpt,
        "url": format!("{}#c{}", i.post_url, i.comment_id),
        "approved_at": rfc3339(i.approved_at_ms),
    });
    if let Some(r) = &i.replied_to {
        comment["reply_to"] = json!({ "comment_id": r.comment_id, "author": r.author });
    }
    let data: Value = json!({
        "comment": comment,
        "post": { "title": i.post_title, "url": i.post_url },
    });
    json!({
        "id": id,
        "type": event.as_str(),
        "created_at": rfc3339(now_ms),
        "data": data,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::{ApprovedItem, RepliedTo, plan};
    use crate::tests::FakeCrypto;
    use plumblog_store::Webhook;
    use serde_json::Value;

    fn hook(id: i64, events: &str, enabled: bool) -> Webhook {
        Webhook {
            id,
            url: "https://hooks.example.com/in".into(),
            events: events.into(),
            secret: String::new(),
            enabled,
            created_at: 0,
            comment_cursor: 0,
        }
    }

    fn item(id: i64, reply: bool) -> ApprovedItem {
        ApprovedItem {
            comment_id: id,
            author: format!("Reader {id}"),
            excerpt: format!("Comment {id}"),
            post_title: "Hello".into(),
            post_url: "https://blog.example/hello".into(),
            replied_to: reply.then(|| RepliedTo {
                comment_id: 1,
                author: "Ann".into(),
            }),
            approved_at_ms: 1_764_230_400_000,
        }
    }

    const T: i64 = 1_764_230_460_000;

    fn run(hooks: &[Webhook], items: &[ApprovedItem]) -> Vec<(i64, String, Value)> {
        plan(hooks, items, &FakeCrypto::default(), T)
            .unwrap()
            .into_iter()
            .map(|d| {
                (
                    d.webhook_id,
                    d.event,
                    serde_json::from_str(&d.payload).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn a_root_comment_makes_an_approved_event_and_never_a_replied_one() {
        let out = run(
            &[hook(1, "comment.approved,comment.replied", true)],
            &[item(7, false)],
        );
        assert_eq!(out.len(), 1);
        let (w, event, v) = &out[0];
        assert_eq!((*w, event.as_str()), (1, "comment.approved"));
        assert_eq!(v["type"], "comment.approved");
        assert_eq!(v["created_at"], "2025-11-27T08:01:00.000Z");
        let c = &v["data"]["comment"];
        assert_eq!(c["id"], 7);
        assert_eq!(c["author"], "Reader 7");
        assert_eq!(c["excerpt"], "Comment 7");
        assert_eq!(c["url"], "https://blog.example/hello#c7");
        assert_eq!(c["approved_at"], "2025-11-27T08:00:00.000Z");
        assert!(c.get("reply_to").is_none());
        assert_eq!(v["data"]["post"]["title"], "Hello");
    }

    #[test]
    fn a_reply_makes_both_events_and_names_who_it_answers() {
        let out = run(
            &[hook(1, "comment.approved,comment.replied", true)],
            &[item(8, true)],
        );
        let events: Vec<&str> = out.iter().map(|(_, e, _)| e.as_str()).collect();
        assert_eq!(events, ["comment.approved", "comment.replied"]);
        for (_, _, v) in &out {
            assert_eq!(v["data"]["comment"]["reply_to"]["comment_id"], 1);
            assert_eq!(v["data"]["comment"]["reply_to"]["author"], "Ann");
        }
    }

    #[test]
    fn each_webhook_gets_only_what_it_asked_for() {
        let hooks = [
            hook(1, "comment.replied", true),
            hook(2, "comment.approved", true),
            hook(3, "post.published,comment.pending", true),
            hook(4, "comment.approved", false),
        ];
        let out = run(&hooks, &[item(8, true)]);
        let got: Vec<(i64, &str)> = out.iter().map(|(w, e, _)| (*w, e.as_str())).collect();
        assert_eq!(got, [(1, "comment.replied"), (2, "comment.approved")]);
        assert!(run(&hooks, &[]).is_empty());
    }

    #[test]
    fn no_address_or_key_is_in_a_body() {
        let out = run(&[hook(1, "comment.replied", true)], &[item(8, true)]);
        let text = out[0].2.to_string();
        assert!(
            !text.contains("email") && !text.contains("key") && !text.contains("ip"),
            "{text}"
        );
    }
}
