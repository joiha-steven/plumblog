//! Scheduled posts go live on the first reader request at or after their time, not up to 10
//! minutes later at the next cron run (which stays as the backstop). The site row every page
//! reads already says when the next one is due (`site.next_due_at`, kept by triggers), so a
//! request with nothing due pays no extra read. The same row carries the stored `this_year`,
//! which goes stale at its year's end the same way (cleared here when no daily run did it).

use std::cell::Cell;

use plumblog_syslog::{Scope, request_id};
use worker::{Env, Request, console_log, console_warn};

use super::db::Db;
use crate::d1::D1Store;

/// Fewest milliseconds between two publish attempts of one isolate after one left a post due
/// (a failure, or more than a run's worth due): requests must not each run it (and log it)
/// again. A publish that cleared everything due sets nothing, so the next due post is on time.
/// entry.mjs waits the same 10 s before it skips the page cache again for the same due time.
const RETRY_MS: i64 = 10_000;

thread_local! {
    /// When a publish of this isolate last left a post due (ms). One thread per isolate.
    static LAST_TRY: Cell<i64> = const { Cell::new(i64::MIN) };
}

fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX)
}

/// Whether a request at `now` publishes: something is due, and no publish of this isolate
/// left one due in the last [`RETRY_MS`].
fn should_publish(due_at: Option<i64>, now: i64, last_try: i64) -> bool {
    due_at.is_some_and(|t| t <= now) && now.saturating_sub(last_try) >= RETRY_MS
}

/// The content version for this request's page key. When a scheduled post is due, publishes
/// the due posts first, exactly as the cron does (`webhooks::publish_job`: at most
/// `PUBLISH_PER_RUN`, each at the version it read with its `post.published` deliveries in the
/// same batch, so two racing requests publish a post once), then reads the version the
/// publish's triggers bumped. 1 query when nothing is due.
///
/// Every read of the page's data comes after this one, on D1's one primary (no read replica,
/// no Sessions API): a page under version `v` holds data at least as new as `v`, never older.
///
/// # Errors
///
/// The site row cannot be read.
pub async fn version(
    d1: &D1Store,
    req: &Request,
    env: &Env,
) -> Result<(u64, &'static str), String> {
    let (v, year) = publish_and_read(d1, req).await?;
    // Test builds: a worker-test holds the request here and writes before its data reads.
    #[cfg(feature = "contract-tests")]
    crate::test_hooks::pause_env(env, &format!("v{v}-{}", now_ms()), "reader:after_version").await;
    #[cfg(not(feature = "contract-tests"))]
    let _ = env;
    Ok((v, year))
}

async fn publish_and_read(d1: &D1Store, req: &Request) -> Result<(u64, &'static str), String> {
    let db = Db(d1);
    let now = now_ms();
    let head = db.head(now).await?;
    let (version, due_at, stale_at) = (head.version, head.due_at, head.stale_at);
    let last_try = LAST_TRY.with(Cell::get);
    let publish = should_publish(due_at, now, last_try);
    // The same rule for a stored this_year past its year (the daily run that clears it
    // stopped): the first request clears it, and every page is drawn again with full dates.
    let expire = should_publish(stale_at, now, last_try);
    if !publish && !expire {
        return Ok((version, head.year));
    }
    let ray = req.headers().get("cf-ray").ok().flatten();
    let scope = Scope::new(request_id(ray.as_deref(), || format!("due{now}")), None);
    if expire {
        match d1.put_this_year(None, now).await {
            Ok(()) => console_log!("{} this_year: stale, cleared", scope.log_prefix()),
            Err(e) => console_warn!("{} this_year: clearing failed: {e}", scope.log_prefix()),
        }
    }
    if publish {
        crate::webhooks::publish_job(d1, &scope).await;
    }
    match db.head(now).await {
        Ok(after) => {
            if after.due_at.is_some_and(|t| t <= now) || after.stale_at.is_some_and(|t| t <= now) {
                LAST_TRY.with(|c| c.set(now));
            }
            Ok((after.version, after.year))
        }
        // The page under the old key is at worst the one from before the publish.
        Err(e) => {
            LAST_TRY.with(|c| c.set(now));
            console_warn!(
                "{} due posts: version re-read failed: {e}",
                scope.log_prefix()
            );
            Ok((version, head.year))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishes_only_when_due_and_not_tried_just_now() {
        assert!(!should_publish(None, 50_000, i64::MIN), "nothing scheduled");
        assert!(
            !should_publish(Some(50_001), 50_000, i64::MIN),
            "not yet due"
        );
        assert!(should_publish(Some(50_000), 50_000, i64::MIN), "due now");
        assert!(
            !should_publish(Some(1), 50_000, 45_000),
            "left one due 5 s ago"
        );
        assert!(
            should_publish(Some(1), 50_000, 40_000),
            "left one due 10 s ago"
        );
    }
}
