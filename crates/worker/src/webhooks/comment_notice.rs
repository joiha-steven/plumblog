//! The cron job that tells subscribed webhooks about comments waiting for the owner (comments
//! phase C5). One `comment.pending` delivery per webhook per run at most, built from one read
//! of the pending comments above the webhooks' cursors and queued with the cursor moves in one
//! batch (`WebhookStore::enqueue_comment_notices`): a failed run leaves every cursor where it
//! was and the next run tries again. The reader's request never calls out, so a flood of spam
//! cannot make the Worker call a receiver.

use plumblog_comments::excerpt;
use plumblog_model::CommentId;
use plumblog_store::{CommentStore, QueuedComment, WebhookStore};
use plumblog_syslog::{EventKind, Scope};
use plumblog_webhook::{NOTICE_WINDOW, PendingItem, WebhookEvent, plan_comment_notices, wants};
use worker::{console_error, console_log};

use super::{WebCrypto, ms, now_ms};
use crate::d1::D1Store;

/// Subject of the `job.run` entry.
pub const NOTICE_JOB: &str = "comments.notify";
/// The job's calls when it sends, counted high: the webhook list, the pending read, the
/// settings for the links, the one batch, and its `job.run` entry. With nothing to send it
/// stops after the first or second call ([`notice_used`]).
pub const NOTICE_FIXED: u32 = 5;

/// What a run used, by where it stopped: no subscribed webhook costs the list alone, nothing
/// new one call more, a send all of [`NOTICE_FIXED`].
#[must_use]
pub const fn notice_used(stage: u32) -> u32 {
    if stage > NOTICE_FIXED {
        NOTICE_FIXED
    } else {
        stage
    }
}

fn item(q: &QueuedComment, url: &crate::pages::PostUrls) -> PendingItem {
    PendingItem {
        id: q.comment.id.0,
        // The name is the reader's own text: plain and capped like the comment.
        name: excerpt(&q.comment.author_name),
        excerpt: excerpt(&q.comment.body),
        post_title: q.post_title.clone(),
        post_url: url.url(&q.post_lang, &q.post_slug),
    }
}

/// Queues the notices due and returns the subrequests used (counted high). Not run on the
/// daily slot, whose budget the daily jobs take: its comments wait for the next run.
pub async fn notice_job(store: &D1Store, scope: &Scope) -> u32 {
    let prefix = scope.log_prefix();
    let report = |m: &str| console_error!("{m}");
    let now = now_ms();
    let fail = async |e: plumblog_model::Error, used: u32| {
        console_error!("{prefix} job.run {NOTICE_JOB} failed: {e}");
        let event = scope
            .event(EventKind::ScheduledJob, ms(now))
            .subject(NOTICE_JOB)
            .error(e.code);
        plumblog_syslog::record(store, event, report).await;
        notice_used(used + 1)
    };
    let webhooks = match store.list_webhooks().await {
        Ok(w) => w,
        Err(e) => return fail(e, 1).await,
    };
    let Some(floor) = webhooks
        .iter()
        .filter(|w| wants(w, WebhookEvent::CommentPending))
        .map(|w| w.comment_cursor)
        .min()
    else {
        return notice_used(1);
    };
    let window = match store.pending_after(CommentId(floor), NOTICE_WINDOW).await {
        Ok(w) => w,
        Err(e) => return fail(e, 2).await,
    };
    if window.items.is_empty() {
        return notice_used(2);
    }
    let urls = crate::pages::post_urls(store).await;
    let items: Vec<PendingItem> = window.items.iter().map(|q| item(q, &urls)).collect();
    let notices = match plan_comment_notices(
        &webhooks,
        &items,
        window.waiting,
        &urls.at("/admin/comments"),
        &WebCrypto,
        now,
    ) {
        Ok(n) => n,
        Err(e) => return fail(e, 3).await,
    };
    let queued = match store.enqueue_comment_notices(&notices).await {
        Ok(n) => n,
        Err(e) => return fail(e, 4).await,
    };
    console_log!(
        "{prefix} job.run {NOTICE_JOB} comments={} notices={queued}",
        items.len()
    );
    let event = scope
        .event(EventKind::ScheduledJob, ms(now))
        .subject(NOTICE_JOB)
        .field("comments", &items.len().to_string())
        .field("notices", &queued.to_string());
    plumblog_syslog::record(store, event, report).await;
    NOTICE_FIXED
}
