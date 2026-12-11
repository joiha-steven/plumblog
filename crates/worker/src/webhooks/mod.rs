//! Outgoing webhooks on the Worker: `WebCrypto`, `fetch`, the `WEBHOOK_KEY` secret, and the
//! jobs that queue and send deliveries (logic in `plumblog_webhook`).

mod comment_events;
mod comment_notice;
pub(crate) mod crypto;
mod http;
#[cfg(feature = "contract-tests")]
pub mod test_routes;

#[cfg(feature = "contract-tests")]
use plumblog_model::PostId;
use plumblog_model::Result;
#[cfg(feature = "contract-tests")]
use plumblog_store::PostStore;
use plumblog_store::{PostStatus, WebhookStore};
use plumblog_syslog::{EventKind, Scope};
use plumblog_webhook::{
    DELIVERY_JOB, MAX_PER_RUN, Policy, PostInfo, SealKey, Sender, event_for, new_deliveries,
};
use worker::{Env, console_error, console_log};

use crate::d1::{D1Store, DuePost, PostDelivery};
pub use comment_events::{EVENTS_FIXED, EVENTS_JOB, events_job};
pub use comment_notice::{
    NOTICE_FIXED, NOTICE_JOB, gate_says_none, gate_says_yes, notice_job, start_cursor,
};
pub use crypto::WebCrypto;
pub use http::Fetch;

/// Worker secret holding the key that seals signing secrets (base64 of 32 bytes).
pub const KEY_VAR: &str = "WEBHOOK_KEY";

/// Subject of the `job.run` entry for scheduled publishing.
pub const PUBLISH_JOB: &str = "posts.publish_due";

/// Free plan: 50 subrequests per invocation (`plumblog_model::plan::FREE`; the cron's hand-counted
/// budgets are sized for it, and a paid site's prerender adds its larger cap on top). Counted conservatively as if every D1 call
/// counts like a `fetch` (Cloudflare documents `fetch` and cache calls; D1 is not clearly
/// separate), so a run cannot fail half-way on the cap and resend after the lease.
pub const SUBREQUESTS: u32 = plumblog_model::plan::FREE.subrequests;
/// A delivery run's own calls before sending: claim, list webhooks.
pub const DELIVERY_FIXED: u32 = 2;
/// Per delivery: the `fetch`, `finish_attempt`, and its `webhook.delivery` log entry.
pub const PER_DELIVERY: u32 = 3;
/// The publish job's calls when it publishes, however many posts: `due_posts`, the webhook
/// list, the settings for the posts' URLs, the one batch that publishes and queues, and its
/// `job.run` entry. Nothing is read or written per post (a worker-test measures it:
/// tools/worker-test/r2cron.test.mjs).
pub const PUBLISH_FIXED: u32 = 5;
/// The system log retention job at most: its deletes (`Retention::default().passes`, while
/// each is full) and its `job.run` entry. A run uses `passes_for(deleted) + 1`.
pub const RETENTION_USED: u32 = 3 + 1;
/// The delivery prune job at most: its deletes (`PRUNE_PASSES`) and its `job.run` entry.
pub const PRUNE_USED: u32 = plumblog_webhook::PRUNE_PASSES + 1;
/// The expired-sessions job: its one bounded delete and its `job.run` entry.
pub const SESSIONS_USED: u32 = 2;
/// The anonymity sweep at most: its passes, each one batch, and the `job.run` entry it writes
/// only when it fails (a no-op batch while the mode is off).
pub const ANONYMITY_USED: u32 = plumblog_store::anonymity::SWEEP_PASSES + 1;
/// The daily `this_year` write (`jobs::this_year_job`): one statement, and the `job.run` entry
/// it writes only when it fails.
pub const THIS_YEAR_USED: u32 = 1 + 1;
/// The daily jobs together, at most.
pub const DAILY_JOBS: u32 =
    RETENTION_USED + PRUNE_USED + SESSIONS_USED + ANONYMITY_USED + THIS_YEAR_USED;
/// Calls the JS cron gate (`crates/worker/js/entry.mjs`, `due`) makes before it hands a
/// normal run to the wasm: one D1 query and at most one R2 head. On the daily run it makes
/// none ([`gate_used`]). They share the run's [`SUBREQUESTS`], so every run starts with them
/// counted; tools/worker-test adds the gate's logged calls to each run's count.
pub const GATE_SUBREQUESTS: u32 = 2;
/// The gate's calls before this run's jobs.
#[must_use]
pub const fn gate_used(daily: bool) -> u32 {
    if daily { 0 } else { GATE_SUBREQUESTS }
}
/// What a run spends besides publishing, at most: the daily jobs, or the gate on other runs.
const DAILY_OR_GATE: u32 = if DAILY_JOBS > GATE_SUBREQUESTS {
    DAILY_JOBS
} else {
    GATE_SUBREQUESTS
};
/// Most posts one cron run publishes. Their cost in subrequests is flat ([`PUBLISH_FIXED`]);
/// this bounds the one batch (a post's update plus up to 15 delivery rows) and the payloads
/// built in one run. Further due posts go live 10 min later with their events; none is
/// published without its `post.published` queued in the same batch.
pub const PUBLISH_PER_RUN: u32 = 14;
const _: () = assert!(
    PUBLISH_FIXED + DAILY_OR_GATE <= SUBREQUESTS,
    "publishing and the daily jobs (or the gate) must fit one run"
);

/// Subrequests the publish job may use when `n` posts are due, counted high (the settings
/// read is skipped on a site with no enabled webhook).
#[must_use]
pub const fn publish_used(n: u32) -> u32 {
    if n == 0 { 1 } else { PUBLISH_FIXED }
}

/// Most deliveries sent after a response (`waitUntil`, which gets 30 s past the response):
/// two slow receivers at the 10 s timeout still fit. The rest wait for the next cron run.
pub const AFTER_RESPONSE: u32 = 2;

/// How many deliveries fit after `used` subrequests: never more than
/// [`plumblog_webhook::MAX_PER_RUN`]. A normal cron run uses 3 (gate 2, `publish_due` 1), so
/// it sends up to (50 - 3 - 2) / 3 = 15; the daily run at most 42 before deliveries (publish 5,
/// upkeep 16, package update check 17 (`package_updates::MAX_CALLS`), salts 4), so 2; a quiet
/// site uses far less and sends more.
#[must_use]
pub fn delivery_limit(used: u32) -> u32 {
    (SUBREQUESTS
        .saturating_sub(used)
        .saturating_sub(DELIVERY_FIXED)
        / PER_DELIVERY)
        .min(MAX_PER_RUN)
}

/// Lets a test build deliver to the local receiver (`http://127.0.0.1:<port>`). Second lock
/// besides the cargo feature: only tools/wrangler.dev.toml sets it.
#[cfg(feature = "contract-tests")]
const TEST_RECEIVER_VAR: &str = "PLUMBLOG_WEBHOOK_TEST_RECEIVER";

/// The URL policy for this Worker. Always [`Policy::Production`] in a release build.
#[must_use]
pub fn policy(env: &Env) -> Policy {
    #[cfg(feature = "contract-tests")]
    if env
        .var(TEST_RECEIVER_VAR)
        .map(|v| v.to_string())
        .ok()
        .as_deref()
        == Some("allow-loopback-http")
    {
        return Policy::AllowLoopbackHttpForTests;
    }
    let _ = env;
    Policy::Production
}

fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX)
}

pub(crate) fn ms(t: i64) -> u64 {
    u64::try_from(t).unwrap_or(0)
}

/// What payloads say about post `id`, as stored now (the test routes' emit).
#[cfg(feature = "contract-tests")]
async fn post_info(store: &D1Store, id: PostId) -> Result<PostInfo> {
    let urls = crate::pages::post_urls(store).await;
    let post = store.get_post(id).await?;
    let url = urls.url(&post.lang, &post.slug);
    Ok(PostInfo::from_post(&post, url))
}

/// Publishes up to [`PUBLISH_PER_RUN`] due scheduled posts with their `post.published`
/// deliveries in the same batch (`D1Store::publish_posts`), through the same [`event_for`]
/// the write routes use: a run killed at any point leaves each post either still scheduled or
/// live with its deliveries queued. When the deliveries cannot be built (the webhook list or
/// the RNG fails) nothing is published: the posts stay due for the next run, and the
/// failure is logged. Returns the subrequests it used.
pub async fn publish_job(store: &D1Store, scope: &Scope) -> u32 {
    let prefix = scope.log_prefix();
    let report = |m: &str| console_error!("{m}");
    let now = now_ms();
    let fail = async |e: plumblog_model::Error, used: u32| {
        console_error!("{prefix} job.run {PUBLISH_JOB} failed: {e}");
        let event = scope
            .event(EventKind::ScheduledJob, ms(now))
            .subject(PUBLISH_JOB)
            .error(e.code);
        plumblog_syslog::record(store, event, report).await;
        used + 1
    };
    let due = match store.due_posts(now, PUBLISH_PER_RUN).await {
        Ok(due) => due,
        Err(e) => return fail(e, 1).await,
    };
    if due.is_empty() {
        return publish_used(0);
    }
    let (rows, read_urls) = match publish_deliveries(store, &due, now).await {
        Ok(r) => r,
        // due_posts, list webhooks, settings: counted high.
        Err(e) => return fail(e, 3).await,
    };
    // due_posts, list webhooks, the settings when read, the batch, the job.run entry.
    let used = PUBLISH_FIXED - u32::from(!read_urls);
    let (ids, inserted) = match store.publish_posts(now, &due, &rows).await {
        Ok(r) => r,
        Err(e) => return fail(e, PUBLISH_FIXED - 1).await,
    };
    let published: Vec<i64> = ids.iter().map(|id| id.0).collect();
    // Rows built for the posts that were published, against the rows D1 says it inserted:
    // they differ only when a webhook was deleted between the read and the batch.
    let built = u64::try_from(
        rows.iter()
            .filter(|d| d.post.is_some_and(|p| published.contains(&p.0)))
            .count(),
    )
    .unwrap_or(u64::MAX);
    let queued = inserted;
    if built != inserted {
        console_error!(
            "{prefix} job.run {PUBLISH_JOB} queue gap: built {built} deliveries, inserted {inserted}"
        );
    }
    console_log!(
        "{prefix} job.run {PUBLISH_JOB} published={} deliveries={queued} skipped={}",
        ids.len(),
        due.len() - ids.len()
    );
    let event = scope
        .event(EventKind::ScheduledJob, ms(now))
        .subject(PUBLISH_JOB)
        .field("published", &ids.len().to_string())
        .field("deliveries", &queued.to_string());
    let event = if built == inserted {
        event
    } else {
        event.field("deliveries_built", &built.to_string())
    };
    plumblog_syslog::record(store, event, report).await;
    used
}

/// The `post.published` rows for `due`, each tied to the version its publish writes, and
/// whether the URL settings were read: only when some webhook is enabled.
async fn publish_deliveries(
    store: &D1Store,
    due: &[DuePost],
    now: i64,
) -> Result<(Vec<PostDelivery>, bool)> {
    let webhooks = store.list_webhooks().await?;
    if !webhooks.iter().any(|w| w.enabled) {
        return Ok((Vec::new(), false));
    }
    let urls = crate::pages::post_urls(store).await;
    let mut rows = Vec::new();
    for d in due {
        let after = PostInfo {
            post_id: d.id,
            url: urls.url(&d.lang, &d.slug),
            slug: d.slug.clone(),
            lang: d.lang.clone(),
            title: d.title.clone(),
            status: PostStatus::Published,
            published_at: Some(d.published_at),
            updated_at: d.updated_at,
            previous_url: None,
        };
        let before = PostInfo {
            status: PostStatus::Scheduled,
            ..after.clone()
        };
        if let Some((event, post)) = event_for(Some(&before), Some(&after), false) {
            rows.extend(
                new_deliveries(&webhooks, &WebCrypto, event, &post, now)?
                    .into_iter()
                    .map(|row| PostDelivery {
                        post: Some(d.id),
                        row,
                    }),
            );
        }
    }
    Ok((rows, true))
}

/// The deliveries a post write sends, built before the write so the store queues them in the
/// write's own batch: `before` and `after` are the post on each side of the write (`None`:
/// it does not exist), their `url` left empty and filled here; `before` is `None` for a post
/// the batch inserts. No query when neither side is published (no event is possible); else
/// the webhook list, and the URL settings when some webhook is enabled.
///
/// # Errors
/// The webhook list's or the RNG's error: the caller refuses the write rather than make it
/// without its event.
pub async fn post_write_deliveries(
    store: &D1Store,
    before: Option<PostInfo>,
    after: Option<PostInfo>,
    body_changed: bool,
    now: i64,
) -> Result<Vec<PostDelivery>> {
    let live = |p: &Option<PostInfo>| {
        p.as_ref()
            .is_some_and(|p| p.status == PostStatus::Published)
    };
    if !live(&before) && !live(&after) {
        return Ok(Vec::new());
    }
    let webhooks = store.list_webhooks().await?;
    if !webhooks.iter().any(|w| w.enabled) {
        return Ok(Vec::new());
    }
    let urls = crate::pages::post_urls(store).await;
    let with_url = |p: Option<PostInfo>| {
        p.map(|p| PostInfo {
            url: urls.url(&p.lang, &p.slug),
            ..p
        })
    };
    let (before, after) = (with_url(before), with_url(after));
    let Some((event, post)) = event_for(before.as_ref(), after.as_ref(), body_changed) else {
        return Ok(Vec::new());
    };
    let id = before.is_some().then_some(post.post_id);
    Ok(new_deliveries(&webhooks, &WebCrypto, event, &post, now)?
        .into_iter()
        .map(|row| PostDelivery { post: id, row })
        .collect())
}

/// Sends up to `max` due deliveries, within what is left of the subrequest budget after
/// `used`; with no room left it makes no call at all. Returns the subrequests it may have
/// used, counted high, for the jobs after it (`crate::jobs`).
/// A missing or malformed `WEBHOOK_KEY` sends nothing and leaves every row due; it is
/// logged only when some webhook exists, so a blog without webhooks needs no key. The
/// system log gets it on the `daily` run only (one entry a day, not 144); other runs write
/// the Worker log line alone.
pub async fn deliver_job(
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    used: u32,
    max: u32,
    daily: bool,
) -> u32 {
    let limit = delivery_limit(used).min(max);
    if limit == 0 {
        return 0;
    }
    let prefix = scope.log_prefix();
    let report = |m: &str| console_error!("{m}");
    let raw =
        crate::generated_keys::webhook_key_for_delivery(env, store, scope.request_id().as_str())
            .await;
    if let Err(e) = SealKey::parse(raw.as_deref()) {
        match store.list_webhooks().await {
            Ok(w) if w.is_empty() => return 1,
            _ => {}
        }
        console_error!("{prefix} job.run {DELIVERY_JOB} not sent: {e}");
        if !daily {
            return 1;
        }
        let event = scope
            .event(EventKind::ScheduledJob, ms(now_ms()))
            .subject(DELIVERY_JOB)
            .error(e.code);
        plumblog_syslog::record(store, event, report).await;
        return 2;
    }
    let sender = Sender {
        store,
        crypto: &WebCrypto,
        http: &Fetch,
        raw_key: raw.as_deref(),
        policy: policy(env),
    };
    match sender.deliver_due(scope, now_ms, limit, report).await {
        Ok(run) if run.claimed == 0 => DELIVERY_FIXED,
        Ok(run) => {
            console_log!(
                "{prefix} job.run {DELIVERY_JOB} claimed={} delivered={} failed={} skipped={}",
                run.claimed,
                run.delivered,
                run.failed,
                run.skipped
            );
            DELIVERY_FIXED + u32::try_from(run.claimed).unwrap_or(limit) * PER_DELIVERY
        }
        Err(e) => {
            console_error!("{prefix} job.run {DELIVERY_JOB} failed: {e}");
            DELIVERY_FIXED + limit * PER_DELIVERY
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DAILY_JOBS, DELIVERY_FIXED, GATE_SUBREQUESTS, PER_DELIVERY, PUBLISH_PER_RUN, SUBREQUESTS,
        delivery_limit, gate_used, publish_used,
    };

    /// One event to every webhook fits one normal cron run (`plumblog_store::MAX_WEBHOOKS`).
    #[test]
    fn the_webhook_cap_fits_one_cron_run() {
        let normal = delivery_limit(gate_used(false) + publish_used(0));
        assert!(
            u32::try_from(plumblog_store::MAX_WEBHOOKS).unwrap() <= normal,
            "{normal}"
        );
    }

    #[test]
    fn runs_stay_inside_the_subrequest_cap() {
        for used in 0..=SUBREQUESTS - DELIVERY_FIXED {
            let n = delivery_limit(used);
            assert!(
                used + DELIVERY_FIXED + n * PER_DELIVERY <= SUBREQUESTS,
                "{used}"
            );
        }
        assert_eq!(delivery_limit(gate_used(false) + 1), 15, "normal cron run");
        assert_eq!(
            delivery_limit(gate_used(true) + 1 + DAILY_JOBS),
            10,
            "daily cron run, nothing to publish"
        );
        assert_eq!(delivery_limit(60), 0);
    }

    /// The whole cron run, worst case: the JS gate, the most posts published, the daily jobs,
    /// then deliveries in what is left (none claimed when nothing is left).
    #[test]
    fn a_cron_run_stays_inside_the_cap_on_the_publish_path() {
        assert_eq!(PUBLISH_PER_RUN, 14);
        for n in 0..=PUBLISH_PER_RUN {
            for is_daily in [false, true] {
                let daily = if is_daily { DAILY_JOBS } else { 0 };
                let used = gate_used(is_daily) + publish_used(n) + daily;
                let d = delivery_limit(used);
                let deliver = if d == 0 {
                    0
                } else {
                    DELIVERY_FIXED + d * PER_DELIVERY
                };
                assert!(used + deliver <= SUBREQUESTS, "n={n} daily={daily}");
            }
        }
        // Publishing costs the same whatever the count; the daily jobs at their most.
        assert_eq!(publish_used(PUBLISH_PER_RUN) + DAILY_JOBS, 21);
        assert_eq!(GATE_SUBREQUESTS + publish_used(PUBLISH_PER_RUN), 7);
    }

    /// The daily jobs' budgets are their passes plus the `job.run` entry.
    #[test]
    fn daily_job_budgets_follow_their_passes() {
        use super::{ANONYMITY_USED, PRUNE_USED, RETENTION_USED, SESSIONS_USED};
        assert_eq!(
            RETENTION_USED,
            plumblog_syslog::Retention::default().passes + 1
        );
        assert_eq!(PRUNE_USED, plumblog_webhook::PRUNE_PASSES + 1);
        assert_eq!(SESSIONS_USED, 2);
        assert_eq!(ANONYMITY_USED, plumblog_store::anonymity::SWEEP_PASSES + 1);
        // The anonymity sweep added 4 (its 3 passes and a failure entry), `this_year` 2.
        assert_eq!(DAILY_JOBS, 16);
    }
}
