//! Outgoing webhooks (issues #180, #210): list, create, enable or disable, delete, rotate the
//! secret. Owner work (`settings.manage`), like the other site settings; an owner-scope token may
//! do it too. The signing secret is shown once, in the create or rotate answer, and never logged:
//! the system log gets the webhook id, its host and events, never its full URL (a path may carry
//! a token).

use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{LastDelivery, Webhook, WebhookStore};
use plumblog_syslog::EventKind;
use plumblog_webhook::{Birth, Policy, WebhookEvent, create_webhook, rotate_secret, ssrf};

use super::Input;
use super::invalid;
use crate::api::body::{Out, object, quote};
use crate::api::{Ctx, Principal, Reply};
use crate::webhooks::{WebCrypto, policy};

/// The events of a stored row, known codes only (a row from a newer version may hold more).
fn events(w: &Webhook) -> Vec<WebhookEvent> {
    w.events
        .split(',')
        .filter_map(|c| WebhookEvent::parse(c.trim()))
        .collect()
}

/// Key for key as `shape::WEBHOOK`. Fields are named one by one so the secret never reaches
/// the answer.
fn webhook_json(w: &Webhook, secret: Option<&str>) -> String {
    let codes: Vec<String> = events(w).iter().map(|e| quote(e.as_str())).collect();
    let mut fields = vec![
        ("id", Out::Int(w.id)),
        ("url", Out::Str(w.url.clone())),
        ("events", Out::Raw(format!("[{}]", codes.join(",")))),
        ("enabled", Out::Bool(w.enabled)),
        ("created_at", Out::Int(w.created_at)),
    ];
    if let Some(s) = secret {
        fields.push(("secret", Out::Str(s.to_owned())));
    }
    object(&fields)
}

/// Key for key as `shape::WEBHOOK_DELIVERY`. Named one by one: the payload is never read, so it
/// cannot reach the answer.
fn delivery_json(d: &LastDelivery) -> String {
    object(&[
        ("event", Out::Str(d.event.clone())),
        ("created_at", Out::Int(d.created_at_ms)),
        ("state", Out::Str(d.state().as_str().to_owned())),
        ("attempts", Out::Int(d.attempts)),
        ("status", d.last_status.map_or(Out::Null, Out::Int)),
        ("error", d.last_error.clone().map_or(Out::Null, Out::Str)),
    ])
}

/// A list item: [`webhook_json`] and `"last_delivery"` last (`shape::WEBHOOK_ITEM`).
fn item_json(w: &Webhook, last: Option<&LastDelivery>) -> String {
    let mut j = webhook_json(w, None);
    j.pop(); // the closing brace
    let d = last.map_or_else(|| "null".to_owned(), delivery_json);
    format!("{j},\"last_delivery\":{d}}}")
}

/// The `events` field: a non-empty array of known codes.
fn parse_events(input: &Input) -> Result<Vec<WebhookEvent>> {
    let allowed = || {
        let codes: Vec<&str> = WebhookEvent::ALL.iter().map(|e| e.as_str()).collect();
        invalid(
            "events",
            &format!("a non-empty array of {}", codes.join(", ")),
        )
    };
    let codes = input.strs("events").ok_or_else(allowed)?;
    if codes.is_empty() {
        return Err(allowed());
    }
    codes
        .iter()
        .map(|c| WebhookEvent::parse(c).ok_or_else(allowed))
        .collect()
}

/// The host of a webhook's URL, for the log; never the port, path, query or userinfo. A stored
/// URL the policy now refuses (a narrowed rule, such as port 443 only) still names its host, so
/// the owner can tell which webhook changed.
fn host(url: &str, pol: Policy) -> String {
    ssrf::check(url, pol).map_or_else(|_| raw_host(url), |t| t.host)
}

/// The authority's host, read as text without any policy (`host` falls back to it).
fn raw_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host_port.find(']') {
        Some(end) if host_port.starts_with('[') => &host_port[..=end],
        _ => host_port.split(':').next().unwrap_or_default(),
    };
    host.to_ascii_lowercase()
}

async fn find(ctx: &Ctx, id: i64) -> Result<Webhook> {
    ctx.store
        .list_webhooks()
        .await?
        .into_iter()
        .find(|w| w.id == id)
        .ok_or_else(|| Error::new(ErrorCode::NotFound, format!("webhook {id} not found")))
}

async fn log(ctx: &Ctx, p: &Principal, w: &Webhook, action: &str) {
    let codes: Vec<&str> = events(w).iter().map(|e| e.as_str()).collect();
    let event = p
        .event(ctx, EventKind::SettingsChanged)
        .subject(&format!("webhook {}", w.id))
        .field("action", action)
        .field("host", &host(&w.url, policy(&ctx.env)))
        .field("events", &codes.join(","));
    ctx.syslog(event).await;
}

/// `GET /api/v1/webhooks`: every webhook by id with its newest delivery, never a secret.
pub async fn list(ctx: &Ctx) -> Result<Reply> {
    let items: Vec<String> = ctx
        .store
        .list_webhooks_with_last_delivery()
        .await?
        .iter()
        .map(|(w, last)| item_json(w, last.as_ref()))
        .collect();
    Ok(Reply::json(
        200,
        object(&[("webhooks", Out::Raw(format!("[{}]", items.join(","))))]),
    ))
}

/// `WEBHOOK_KEY` to seal with: the Worker secret, else the one the Worker made for itself.
async fn key(ctx: &Ctx) -> Result<String> {
    let rid = ctx.request_id.as_str();
    crate::generated_keys::webhook_key(&ctx.env, &ctx.store, ctx.now, rid).await
}

/// `POST /api/v1/webhooks` `{url, events}`: 201 with the webhook and its `whsec_` secret.
/// The URL rule is the one every send checks again. Nothing is saved on any error.
pub async fn create(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let url = input.str("url").unwrap_or_default();
    let events = parse_events(input)?;
    let pol = policy(&ctx.env);
    let raw = key(ctx).await?;
    let cursor = crate::webhooks::start_cursor(&ctx.store, &events).await?;
    let made = create_webhook(
        &ctx.store,
        &WebCrypto,
        Some(raw.as_str()),
        url,
        &events,
        pol,
        Birth {
            now_ms: ctx.now,
            comment_cursor: cursor,
        },
    )
    .await
    .map_err(|e| {
        let rid = ctx.request_id.as_str();
        // The reason code only; the URL may hold a token.
        if e.code == ErrorCode::WebhookUrlBlocked {
            worker::console_warn!("[{rid}] webhook.create refused: {}", e.detail);
            e.at("url")
        } else {
            worker::console_error!("[{rid}] webhook.create failed: {e}");
            e
        }
    });
    let made = match made {
        Ok(m) => m,
        Err(e) => {
            if e.code == ErrorCode::WebhookKeyInvalid {
                // The owner must set the Worker secret: say so where they look.
                let event = p
                    .event(ctx, EventKind::Error)
                    .subject("webhook.create")
                    .error(e.code);
                ctx.syslog(event).await;
            }
            return Err(e);
        }
    };
    // No read after the write: if it failed, the secret (shown once) would be lost while the
    // webhook exists, and a retry would add a duplicate.
    log(ctx, p, &made.webhook, "webhook.create").await;
    Ok(Reply::json(
        201,
        webhook_json(&made.webhook, Some(&made.secret)),
    ))
}

/// `PATCH /api/v1/webhooks/{id}` `{enabled}`: 200 with the webhook. A disabled webhook gets
/// no new deliveries; ones already queued are dropped when their turn comes.
pub async fn update(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let mut w = find(ctx, input.id()).await?;
    let enabled = input.bool("enabled").unwrap_or(w.enabled);
    if w.enabled != enabled {
        w.enabled = enabled;
        if enabled {
            // Back on: what waited meanwhile is not announced as news (the cursor only rises).
            w.comment_cursor = crate::webhooks::start_cursor(&ctx.store, &events(&w)).await?;
        }
        ctx.store.update_webhook(&w).await?;
        let action = if enabled {
            "webhook.enable"
        } else {
            "webhook.disable"
        };
        log(ctx, p, &w, action).await;
    }
    Ok(Reply::json(200, webhook_json(&w, None)))
}

/// `DELETE /api/v1/webhooks/{id}`: 204; its queued deliveries go too (FK cascade).
pub async fn delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let w = find(ctx, input.id()).await?;
    ctx.store.delete_webhook(w.id).await?;
    log(ctx, p, &w, "webhook.delete").await;
    Ok(Reply::empty())
}

/// `POST /api/v1/webhooks/{id}/secret`: 200 with the webhook as written and its new `whsec_`
/// secret, once. The old secret stops working at once (no overlap, docs/ARCHITECTURE.md).
/// One write, no read after it: a failed read would lose the only copy of the new secret.
pub async fn rotate(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let raw = key(ctx).await?;
    let made = match rotate_secret(&ctx.store, &WebCrypto, Some(raw.as_str()), input.id()).await {
        Ok(m) => m,
        Err(e) => {
            let rid = ctx.request_id.as_str();
            if e.code == ErrorCode::WebhookKeyInvalid {
                worker::console_error!("[{rid}] webhook.rotate failed: {e}");
                // The owner must set the Worker secret: say so where they look.
                let event = p
                    .event(ctx, EventKind::Error)
                    .subject("webhook.rotate_secret")
                    .error(e.code);
                ctx.syslog(event).await;
            } else if e.code != ErrorCode::NotFound {
                worker::console_error!("[{rid}] webhook.rotate failed: {e}");
            }
            return Err(e);
        }
    };
    log(ctx, p, &made.webhook, "webhook.secret_rotated").await;
    Ok(Reply::json(
        200,
        webhook_json(&made.webhook, Some(&made.secret)),
    ))
}

#[cfg(test)]
mod tests {
    use super::{host, item_json, webhook_json};
    use plumblog_store::{LastDelivery, Webhook};
    use plumblog_webhook::Policy;

    /// A stored URL the policy now refuses (a port other than 443, decision
    /// 2026-12-03-webhook-port-443-only) still logs its host, and never its port, path, query or
    /// userinfo.
    #[test]
    fn host_is_logged_for_a_refused_url_too() {
        for (url, want) in [
            ("https://hooks.example.com/in?t=1", "hooks.example.com"),
            ("https://hooks.example.com:8443/in?t=1", "hooks.example.com"),
            ("https://u:p@Hooks.Example.com:8080#x", "hooks.example.com"),
            ("https://[2606:4700::1111]:22/x", "[2606:4700::1111]"),
            ("https://10.0.0.1/x", "10.0.0.1"),
        ] {
            assert_eq!(host(url, Policy::Production), want, "{url}");
        }
    }

    fn row() -> Webhook {
        Webhook {
            id: 3,
            url: "https://hooks.example.com/in".into(),
            events: "post.published,future.event".into(),
            secret: "v1:sealed-secret-text".into(),
            enabled: true,
            created_at: 9,
            comment_cursor: 0,
        }
    }

    /// The stored (sealed) secret never reaches an answer; unknown event codes are left out.
    #[test]
    fn json_holds_no_stored_secret() {
        let j = webhook_json(&row(), None);
        assert!(!j.contains("secret"), "{j}");
        assert_eq!(
            j,
            r#"{"id":3,"url":"https://hooks.example.com/in","events":["post.published"],"enabled":true,"created_at":9}"#
        );
        let made = webhook_json(&row(), Some("whsec_x"));
        assert!(made.ends_with(r#","secret":"whsec_x"}"#), "{made}");
        assert!(!made.contains("sealed"), "{made}");
    }

    /// The list item carries the delivery's state and error, and nothing that could be a
    /// payload or secret.
    #[test]
    fn item_shows_the_last_delivery_only() {
        assert!(item_json(&row(), None).ends_with(r#","last_delivery":null}"#));
        let last = LastDelivery {
            event: "post.published".into(),
            created_at_ms: 5,
            attempts: 2,
            next_at_ms: Some(9),
            last_status: Some(500),
            last_error: Some("status".into()),
        };
        let j = item_json(&row(), Some(&last));
        assert!(
            j.ends_with(r#","last_delivery":{"event":"post.published","created_at":5,"state":"retrying","attempts":2,"status":500,"error":"status"}}"#),
            "{j}"
        );
        assert!(!j.contains("secret") && !j.contains("payload"), "{j}");
    }
}
