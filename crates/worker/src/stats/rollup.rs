//! The nightly stats jobs: the rollup of finished UTC days into `stats_daily`, and the salt
//! cleanup (docs/ARCHITECTURE.md, Analytics). The rollup runs in the cron runs of 00:20-01:29
//! UTC while one of the last [`BACKFILL_DAYS`] lacks its `site` row, so yesterday is final soon
//! after midnight and the read routes never compute a past day live; the JS gate
//! (crates/worker/js/entry.mjs, `due`) names "stats" for those runs, and
//! tools/worker-test/crongate.test.mjs pins it. The salt cleanup runs in the 03:10 daily run.

use std::collections::BTreeSet;

use plumblog_model::ErrorCode;
use plumblog_syslog::Scope;
use worker::{Env, console_error, console_log};

use super::client::{AeRow, Client, count, text};
use super::rows::{self, DailyRow};
use super::sql::{self, Day};
use super::{DAY_LOOKUPS, DAY_QUERIES, StatsError, day_rows, write_days};
use crate::d1::{D1Store, text as bind};
use crate::webhooks::{
    DAILY_JOBS, DELIVERY_FIXED, GATE_SUBREQUESTS, PER_DELIVERY, SUBREQUESTS, publish_used,
};

/// Subject of the rollup's subrequest lap.
pub const ROLLUP_JOB: &str = "stats.rollup";
/// Subject of the salt cleanup's subrequest lap.
pub const SALT_JOB: &str = "stats.salt_cleanup";

/// Finished days the rollup looks back over: a day missed (Worker down, AE failing) is done
/// by a later run while still this recent.
pub const BACKFILL_DAYS: i64 = 7;
/// The rollup's window, minutes of the UTC day: seven runs from 00:20, late enough for a point
/// written just before midnight to be readable. Must match `due` in entry.mjs.
const WINDOW_FROM_MIN: i64 = 20;
const WINDOW_TO_MIN: i64 = 90;

/// The `job.run` entry a failed rollup writes (one D1 call): kept free in every run.
const FAILURE_ENTRY: u32 = 1;
/// The rollup's calls before any day: the D1 read of the plugin and the done days, the
/// Analytics Engine count of points per missing day, the one batch marking the days without
/// points done, and [`FAILURE_ENTRY`].
pub const ROLLUP_FIXED: u32 = 3 + FAILURE_ENTRY;
/// One day with points: [`DAY_QUERIES`] Analytics Engine queries (site, 10 breakdowns,
/// search, search with no results, feeds, paths: 15), [`DAY_LOOKUPS`] D1 reads matching paths
/// to posts (settings, redirects, posts: 3), and the batch replacing the day's rows (1): 19.
pub const ROLLUP_PER_DAY: u32 = DAY_QUERIES + DAY_LOOKUPS + 1;
/// Salts deleted per run at most. A hit deletes yesterday's when it makes today's, so the run
/// normally finds none; more wait for the next day.
pub const SALT_DELETES: u32 = 2;
/// The salt cleanup: one R2 list, its deletes and the `job.run` entry it writes only when
/// something failed.
pub const SALT_CLEANUP: u32 = 1 + SALT_DELETES + 1;
/// What these jobs always leave for one webhook delivery.
pub const DELIVERY_RESERVE: u32 = DELIVERY_FIXED + PER_DELIVERY;

// A run in the window (gate reserve, nothing published): 50 - 2 - 1 - 5 - 4 = 38, two days.
// So the window's seven runs do 14 days, over the 7 a back-fill may need. The daily run is
// never in the window, so the daily jobs and the salt cleanup never share a run with it.
const _: () =
    assert!(SUBREQUESTS - publish_used(0) - DAILY_JOBS - SALT_CLEANUP - DELIVERY_RESERVE > 0);
const _: () = assert!(
    SUBREQUESTS - GATE_SUBREQUESTS - publish_used(0) - DELIVERY_RESERVE - ROLLUP_FIXED
        >= 2 * ROLLUP_PER_DAY
);
const _: () = assert!(
    7 * 2 >= BACKFILL_DAYS,
    "the window's runs do every missing day"
);

/// Whether the run scheduled at `ms` (UTC) is in the rollup's window.
#[must_use]
pub fn in_window(ms: f64) -> bool {
    #[expect(clippy::cast_possible_truncation, reason = "unix milliseconds")]
    let minute = (ms as i64).rem_euclid(86_400_000) / 60_000;
    (WINDOW_FROM_MIN..WINDOW_TO_MIN).contains(&minute)
}

/// What a job may spend after `used`, keeping [`DELIVERY_RESERVE`].
#[must_use]
pub fn left(used: u32) -> u32 {
    SUBREQUESTS
        .saturating_sub(used)
        .saturating_sub(DELIVERY_RESERVE)
}

/// The rollup for the run scheduled at `scheduled_ms`, within `budget` subrequests. Returns
/// the subrequests it may have used (each step counted before it runs).
pub async fn rollup_job(
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    scheduled_ms: f64,
    budget: u32,
) -> u32 {
    let prefix = scope.log_prefix();
    let client = match Client::from_env(env) {
        Ok(c) => c,
        Err(missing) => {
            console_log!("{prefix} {ROLLUP_JOB} skipped: {missing} missing or malformed");
            return 0;
        }
    };
    if budget < ROLLUP_FIXED {
        console_log!("{prefix} {ROLLUP_JOB} skipped: budget {budget} left");
        return 0;
    }
    #[expect(clippy::cast_possible_truncation, reason = "unix milliseconds")]
    let today = Day::from_ms(scheduled_ms as i64);
    let days: Vec<Day> = (1..=BACKFILL_DAYS).map(|k| today.minus(k)).collect();
    let mut used = 1;
    let (on, done) = match state(store, &days).await {
        Ok(s) => s,
        Err(e) => {
            console_error!("{prefix} {ROLLUP_JOB} failed: {e}");
            return used + failed(store, scope, ROLLUP_JOB, "state").await;
        }
    };
    if !on {
        console_log!("{prefix} {ROLLUP_JOB} skipped: plugin off");
        return used;
    }
    // Newest first.
    let missing: Vec<Day> = days.into_iter().filter(|d| !done.contains(d)).collect();
    let (Some(&newest), Some(&oldest)) = (missing.first(), missing.last()) else {
        return used;
    };
    used += 1;
    let points = match client
        .query(&sql::day_points(&client.dataset, oldest, newest.next()))
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            console_error!("{prefix} {ROLLUP_JOB} failed: {e}");
            return used + failed(store, scope, ROLLUP_JOB, e.code()).await;
        }
    };
    // A day this run cannot read is treated as having points: never marked done with zeros.
    let with_points = days_with_points(&points).unwrap_or_else(|| {
        console_error!("{prefix} {ROLLUP_JOB} days unreadable in {points:?}; rolling up each");
        missing.iter().copied().collect()
    });
    let empty: Vec<(Day, Vec<DailyRow>)> = missing
        .iter()
        .filter(|d| !with_points.contains(d))
        .map(|d| (*d, rows::site(None)))
        .collect();
    if !empty.is_empty() {
        used += 1;
        if let Err(e) = write_days(store, &empty).await {
            console_error!(
                "{prefix} {ROLLUP_JOB} failed marking {} empty days: {e}",
                empty.len()
            );
            return used + failed(store, scope, ROLLUP_JOB, "empty_days").await;
        }
    }
    let todo: Vec<Day> = missing
        .into_iter()
        .filter(|d| with_points.contains(d))
        .collect();
    let (rolled, fault) = roll_days(&client, store, &prefix, &todo, &mut used, budget).await;
    console_log!(
        "{prefix} {ROLLUP_JOB} days={rolled} empty={} of {}",
        empty.len(),
        todo.len() + empty.len()
    );
    if let Some(why) = fault {
        used += failed(store, scope, ROLLUP_JOB, why).await;
    }
    used
}

/// The days of a day-points answer that have points; `None` if a day does not parse.
fn days_with_points(rows: &[AeRow]) -> Option<BTreeSet<Day>> {
    rows.iter()
        .filter(|r| count(r, "points") > 0)
        .map(|r| Day::parse(text(r, "day")))
        .collect()
}

/// Rolls up `todo` (newest first) while the budget lasts, keeping a call for the failure entry;
/// returns the days written and the code of the first day that failed.
async fn roll_days(
    client: &Client,
    store: &D1Store,
    prefix: &str,
    todo: &[Day],
    used: &mut u32,
    budget: u32,
) -> (usize, Option<&'static str>) {
    let mut rolled = 0;
    let mut fault = None;
    for (i, day) in todo.iter().enumerate() {
        if *used + ROLLUP_PER_DAY + FAILURE_ENTRY > budget {
            console_log!(
                "{prefix} {ROLLUP_JOB} deferred {} days: budget",
                todo.len() - i
            );
            break;
        }
        *used += ROLLUP_PER_DAY;
        let result = match day_rows(client, store, *day, true).await {
            Ok(rows) => write_days(store, &[(*day, rows)])
                .await
                .map_err(StatsError::Store),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            // A refused token or a failing API fails every day alike: stop until the next run.
            console_error!("{prefix} {ROLLUP_JOB} day={day} failed: {e}");
            fault.get_or_insert(e.code());
            if let StatsError::Ae(_) = e {
                break;
            }
            continue;
        }
        rolled += 1;
    }
    (rolled, fault)
}

/// Whether the plugin is on, and which of `days` have their `site` row (1 query).
async fn state(store: &D1Store, days: &[Day]) -> plumblog_model::Result<(bool, BTreeSet<Day>)> {
    let (Some(newest), Some(oldest)) = (days.first(), days.last()) else {
        return Ok((false, BTreeSet::new()));
    };
    let q = store.stmt(
        "stats.rollup_state",
        "SELECT COALESCE((SELECT enabled FROM plugins WHERE id = ?1), 0), \
         (SELECT json_group_array(day) FROM stats_daily WHERE kind = 'site' AND key = '' \
          AND day >= ?2 AND day <= ?3)",
        &[
            bind(plumblog_model::STATS_PLUGIN),
            bind(&oldest.to_string()),
            bind(&newest.to_string()),
        ],
    )?;
    let mut r = store
        .row(q)
        .await?
        .ok_or_else(|| crate::d1::storage("stats.rollup_state", "no row"))?;
    let on = r.flag()?;
    let done: Vec<String> = serde_json::from_str(&r.text()?)
        .map_err(|e| crate::d1::storage("stats.rollup_state", &e.to_string()))?;
    Ok((on, done.iter().filter_map(|d| Day::parse(d)).collect()))
}

/// A failed stats job's row in the system log: one D1 call, which the caller counts.
async fn failed(store: &D1Store, scope: &Scope, job: &str, why: &str) -> u32 {
    let fields = [("why", why)];
    crate::jobs::record_failure(store, scope, job, ErrorCode::StatsJobFailed, &fields).await;
    1
}

/// Deletes salts (`stats/salt/<day>`, R2) older than today, within `budget`. Returns the
/// subrequests used.
pub async fn salt_cleanup(env: &Env, store: &D1Store, scope: &Scope, budget: u32) -> u32 {
    let prefix = scope.log_prefix();
    if budget < SALT_CLEANUP {
        console_log!("{prefix} {SALT_JOB} skipped: budget {budget} left");
        return 0;
    }
    let bucket = match env.bucket("MEDIA") {
        Ok(b) => b,
        Err(e) => {
            console_error!("{prefix} {SALT_JOB} failed: no bucket: {e}");
            return failed(store, scope, SALT_JOB, "bucket").await;
        }
    };
    crate::subrequests::count();
    let listed = match bucket.list().prefix(SALT_PREFIX.to_owned()).execute().await {
        Ok(l) => l.objects(),
        Err(e) => {
            console_error!("{prefix} {SALT_JOB} failed: list: {e}");
            return 1 + failed(store, scope, SALT_JOB, "list").await;
        }
    };
    let today = Day::from_ms(i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX));
    let old: Vec<String> = listed
        .iter()
        .map(worker::Object::key)
        .filter(|k| {
            k.strip_prefix(SALT_PREFIX)
                .and_then(Day::parse)
                .is_some_and(|d| d < today)
        })
        .collect();
    let mut used = 1;
    let mut deleted = 0;
    let mut delete_failed = false;
    for key in old.iter().take(SALT_DELETES as usize) {
        used += 1;
        crate::subrequests::count();
        match bucket.delete(key).await {
            Ok(()) => deleted += 1,
            Err(e) => {
                console_error!("{prefix} {SALT_JOB} failed: delete {key}: {e}");
                delete_failed = true;
            }
        }
    }
    if delete_failed {
        used += failed(store, scope, SALT_JOB, "delete").await;
    }
    console_log!(
        "{prefix} {SALT_JOB} deleted={deleted} left={}",
        old.len() - deleted
    );
    used
}

/// Where stats.mjs keeps each day's visitor salt.
const SALT_PREFIX: &str = "stats/salt/";

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: f64 = 60_000.0;
    /// 2026-11-27T00:00:00Z.
    const DAY: f64 = 1_795_737_600_000.0;

    #[test]
    fn the_window_is_seven_runs_from_0020() {
        let runs: Vec<f64> = (0..144)
            .map(|i| DAY + f64::from(i) * 10.0 * MIN)
            .filter(|t| in_window(*t))
            .collect();
        assert_eq!(runs.len(), 7);
        assert!((runs[0] - (DAY + 20.0 * MIN)).abs() < 1.0);
        assert!(!in_window(DAY + 90.0 * MIN));
        assert!(!in_window(DAY + 190.0 * MIN), "never the daily run");
    }

    #[test]
    fn an_unreadable_day_is_never_taken_for_empty() {
        let row = |d: &str, n: &str| {
            serde_json::json!({"day": d, "points": n})
                .as_object()
                .cloned()
                .unwrap_or_default()
        };
        let ok = days_with_points(&[
            row("2026-11-27 00:00:00", "3"),
            row("2026-11-26 00:00:00", "0"),
        ]);
        assert_eq!(ok, Some(BTreeSet::from([Day(20_784)])));
        assert_eq!(days_with_points(&[row("27/11/2026", "3")]), None);
    }

    #[test]
    fn a_day_costs_nineteen() {
        assert_eq!(ROLLUP_PER_DAY, 19);
        assert_eq!(left(SUBREQUESTS), 0);
        assert_eq!(left(5), 40);
    }
}
