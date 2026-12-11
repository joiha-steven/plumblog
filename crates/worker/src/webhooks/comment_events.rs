//! The cron job that queues `comment.approved` and `comment.replied` deliveries (comments phase
//! C7) from the outbox a trigger fills when a comment becomes visible. Only the cron queues them:
//! the reader's request and the moderator's approval never call out, they only write the row.
//! One batch queues the deliveries and deletes the rows, so a failed run changes nothing.

use plumblog_comments::excerpt;
use plumblog_store::WebhookStore;
use plumblog_syslog::{EventKind, Scope};
use plumblog_webhook::{
    ApprovedItem, EVENTS_WINDOW, RepliedTo, WebhookEvent, plan_comment_events, wants,
};
use worker::{console_error, console_log};

use super::{WebCrypto, ms, now_ms};
use crate::comments::events::EventRow;
use crate::d1::D1Store;

/// Subject of the `job.run` entry.
pub const EVENTS_JOB: &str = "comments.events";
/// The job's calls when it queues, counted high: the outbox read, the webhook list, the settings
/// for the links, the one batch, and its `job.run` entry. With nothing waiting it stops after the
/// first call ([`events_used`]).
pub const EVENTS_FIXED: u32 = 5;

/// What a run used, by where it stopped.
#[must_use]
pub const fn events_used(stage: u32) -> u32 {
    if stage > EVENTS_FIXED {
        EVENTS_FIXED
    } else {
        stage
    }
}

fn item(row: &EventRow, urls: &crate::pages::PostUrls) -> Option<ApprovedItem> {
    let v = row.visible.as_ref()?;
    Some(ApprovedItem {
        comment_id: row.comment_id,
        // The name is the reader's own text: plain and capped like the comment.
        author: excerpt(&v.author),
        excerpt: excerpt(&v.body),
        post_title: v.post_title.clone(),
        post_url: urls.url(&v.post_lang, &v.post_slug),
        replied_to: v.answered.as_ref().map(|(id, name)| RepliedTo {
            comment_id: *id,
            author: excerpt(name),
        }),
        approved_at_ms: row.approved_at_ms,
    })
}

/// Queues what is due and returns the subrequests used (counted high). Not run on the daily
/// slot, whose budget the daily jobs take: the rows wait for the next run.
pub async fn events_job(store: &D1Store, scope: &Scope) -> u32 {
    let prefix = scope.log_prefix();
    let report = |m: &str| console_error!("{m}");
    let now = now_ms();
    let fail = async |e: plumblog_model::Error, used: u32| {
        console_error!("{prefix} job.run {EVENTS_JOB} failed: {e}");
        let event = scope
            .event(EventKind::ScheduledJob, ms(now))
            .subject(EVENTS_JOB)
            .error(e.code);
        plumblog_syslog::record(store, event, report).await;
        events_used(used + 1)
    };
    let rows = match store.comment_event_rows(EVENTS_WINDOW).await {
        Ok(r) => r,
        Err(e) => return fail(e, 0).await,
    };
    let Some(upto) = rows.last().map(|r| r.event_id) else {
        return events_used(1);
    };
    let webhooks = match store.list_webhooks().await {
        Ok(w) => w,
        Err(e) => return fail(e, 1).await,
    };
    let listening = webhooks
        .iter()
        .any(|w| wants(w, WebhookEvent::CommentApproved) || wants(w, WebhookEvent::CommentReplied));
    let urls = crate::pages::post_urls(store).await;
    let items: Vec<ApprovedItem> = if listening {
        rows.iter().filter_map(|r| item(r, &urls)).collect()
    } else {
        // Nobody listens any more: the rows are only dropped.
        Vec::new()
    };
    let deliveries = match plan_comment_events(&webhooks, &items, &WebCrypto, now) {
        Ok(d) => d,
        Err(e) => return fail(e, 3).await,
    };
    let queued = match store.enqueue_comment_events(&deliveries, upto).await {
        Ok(n) => n,
        Err(e) => return fail(e, 4).await,
    };
    console_log!(
        "{prefix} job.run {EVENTS_JOB} comments={} deliveries={queued}",
        items.len()
    );
    let event = scope
        .event(EventKind::ScheduledJob, ms(now))
        .subject(EVENTS_JOB)
        .field("comments", &items.len().to_string())
        .field("deliveries", &queued.to_string());
    plumblog_syslog::record(store, event, report).await;
    EVENTS_FIXED
}
