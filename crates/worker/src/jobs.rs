//! Scheduled jobs. One cron trigger, every 10 minutes (the free plan allows few triggers),
//! dispatched here by the scheduled time: every run publishes due posts and sends due
//! webhook deliveries, then pre-renders reader pages into R2 and deletes retired ones
//! (`pages::prerender`); the run scheduled 03:10-03:19 UTC also prunes the system log, old
//! deliveries and expired sessions, stores the reader dates' year (`this_year_job`), deletes old visitor salts and, last, aborts uploads in parts
//! left unfinished for a day (`media_upload::cleanup`) and, last, the once-a-day update check
//! (`api::v1::update::daily_check`); right after the upkeep it checks installed themes' update
//! indexes (`package_updates::daily`); the runs of 00:20-01:29
//! roll up finished stats days (`stats::rollup`). Each job stands alone: one failing never
//! skips the others. The JS entry's cron gate (`js/entry.mjs`, `due`) runs this only when one
//! of these has work: a change to when a job has work must change the gate too
//! (tools/worker-test/crongate.test.mjs).

use plumblog_model::ErrorCode;
use plumblog_store::anonymity::{self, SWEEP_JOB};
use plumblog_store::{RETENTION_JOB, SESSIONS_JOB, retention_job, sessions_job};
use plumblog_syslog::{EventKind, Retention, Scope, request_id};
use plumblog_webhook::{DELIVERY_JOB, PRUNE_JOB, prune_job, prune_passes};
use worker::{Env, console_error, console_log, js_sys};

use crate::api::v1::media_upload::UPLOADS_JOB;
use crate::api::v1::update::OLD_TOKEN_JOB;
use crate::d1::D1Store;
use crate::mail::{MAIL_JOB, REPLY_JOB, SUBSCRIBE_JOB};
use crate::package_updates::PACKAGE_UPDATES_JOB;
use crate::package_updates::auto::AUTO_JOB;
use crate::pages::PRERENDER_JOB;
use crate::plugin_events::cron::PLUGIN_JOB;
use crate::stats::rollup::{self, ROLLUP_JOB, SALT_JOB};
use crate::webhooks::{self, EVENTS_JOB, NOTICE_JOB, PUBLISH_JOB};

/// A cron run has no `cf-ray`, so its request id is generated. It only links log lines to
/// the admin entry, so `Math.random` is enough.
fn job_id() -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a random float in [0, 1) scaled into u64 range"
    )]
    let n = (js_sys::Math::random() * 1e15) as u64;
    format!("job-{n:x}")
}

/// The updater's cron work, last in the run and outside the hand count (the JS module's own
/// calls): only their rows, one D1 call each, are counted, and only when a call is left. The old
/// minted tokens' cleanup (every run until they are gone) first, so its lap holds its rows
/// alone; then the update check, once a day, which refreshes the release the admin reads.
async fn updater_jobs(
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    scheduled_ms: f64,
    daily: bool,
    used: u32,
) -> u32 {
    let old = crate::api::v1::update::old_token(env, store, scope, used).await;
    crate::subrequests::lap(OLD_TOKEN_JOB, old);
    if !daily {
        return old;
    }
    let left = webhooks::SUBREQUESTS.saturating_sub(used + old);
    old + crate::api::v1::update::daily_check(env, store, scope, scheduled_ms, left).await
}

/// The clock, in ms (the cleanup compares row times with it, not with the scheduled time).
pub(crate) fn now_ms() -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "Date.now() is a whole number of ms well inside i64"
    )]
    let now = js_sys::Date::now() as i64;
    now
}

/// A failed job's one `job.run` row in the system log, with the code the admin shows in plain
/// words and `fields` of context. A failure is the only thing a job writes there: success stays
/// a Worker log line, so the log is not flooded every day. One D1 call, which the job counts in
/// what it returns.
pub(crate) async fn record_failure(
    store: &D1Store,
    scope: &Scope,
    job: &str,
    code: ErrorCode,
    fields: &[(&str, &str)],
) {
    let at = u64::try_from(now_ms()).unwrap_or_default();
    let event = fields.iter().fold(
        scope
            .event(EventKind::ScheduledJob, at)
            .subject(job)
            .error(code),
        |event, (key, value)| event.field(key, value),
    );
    plumblog_syslog::record(store, event, |m| console_error!("{m}")).await;
}

/// The comment-driven jobs of a non-daily run: the owner's notices, the mail digest and the
/// comment events, in what the run has left. Returns the calls they counted.
async fn comment_jobs(env: &Env, store: &D1Store, scope: &Scope) -> u32 {
    let mut used = 0;
    let noticed = webhooks::notice_job(store, scope).await;
    crate::subrequests::lap(NOTICE_JOB, noticed);
    used += noticed;
    // The owner's mail digest, in the same slot and gate: off by default, one D1 read when off.
    let mailed = crate::mail::mail_job(env, store, scope).await;
    crate::subrequests::lap(MAIL_JOB, mailed);
    used += mailed;
    // Readers' subscription confirmations, in the same slot and gate (entry.mjs `due`). Only on
    // the gate's "yes" (`gate_says_yes`): a failed or unknown gate leaves them for the next run.
    let confirmed = if webhooks::gate_says_yes() {
        crate::mail::subscribe_job(env, store, scope).await
    } else {
        0
    };
    crate::subrequests::lap(SUBSCRIBE_JOB, confirmed);
    used += confirmed;
    // Reply notices to subscribers (the outbox a trigger fills), behind the same gate and "yes".
    let replied = if webhooks::gate_says_yes() {
        crate::mail::reply_job(env, store, scope).await
    } else {
        0
    };
    crate::subrequests::lap(REPLY_JOB, replied);
    used += replied;
    // Comment events (approved, replied) from the outbox a trigger fills; same gate flag.
    let events = webhooks::events_job(store, scope).await;
    crate::subrequests::lap(EVENTS_JOB, events);
    used += events;
    used
}

/// The automatic package updates' step (`package_updates::auto`), in what `used` left.
async fn auto_updates(env: &Env, store: &D1Store, scope: &Scope, used: u32) -> u32 {
    let left = webhooks::SUBREQUESTS.saturating_sub(used);
    let counted = crate::package_updates::auto::run(env, store, scope, left).await;
    crate::subrequests::lap(AUTO_JOB, counted);
    counted
}

const DAY_MS: f64 = 86_400_000.0;
/// The daily jobs' slot: minutes 190..200 of the UTC day (03:10-03:19), which holds exactly
/// one `*/10` run. A missed run skips one day; retention catches up the next.
const DAILY_FROM_MIN: f64 = 190.0;
const DAILY_TO_MIN: f64 = 200.0;

/// The automatic updates' slot: minutes 200..210 (03:20-03:29), the run after the daily one
/// (`package_updates::auto`: it needs a run's calls of its own). entry.mjs `due` wakes the wasm
/// for it when the owner switched an automatic update on.
const AUTO_FROM_MIN: f64 = 200.0;
const AUTO_TO_MIN: f64 = 210.0;

/// Whether the run scheduled at `scheduled_ms` (UTC) is the automatic updates' slot.
#[must_use]
pub fn is_auto_slot(scheduled_ms: f64) -> bool {
    let minute = (scheduled_ms.rem_euclid(DAY_MS) / 60_000.0).floor();
    (AUTO_FROM_MIN..AUTO_TO_MIN).contains(&minute)
}

/// Whether the run scheduled at `scheduled_ms` (UTC) also runs the daily jobs.
#[must_use]
pub fn is_daily(scheduled_ms: f64) -> bool {
    let minute = (scheduled_ms.rem_euclid(DAY_MS) / 60_000.0).floor();
    (DAILY_FROM_MIN..DAILY_TO_MIN).contains(&minute)
}

/// Runs the jobs due at `scheduled_ms`. Failures go to the Worker log and, where storage
/// works, to the system log with an error code; a cron handler has no one to return them to.
pub async fn run(env: &Env, scheduled_ms: f64) {
    // Test builds: count only this run's calls (`crate::subrequests`).
    #[cfg(feature = "contract-tests")]
    crate::subrequests::take();
    let scope = Scope::new(request_id(None, job_id), None);
    let prefix = scope.log_prefix();
    let store = match env.d1("DB") {
        Ok(db) => D1Store::new(db),
        Err(e) => {
            console_error!("{prefix} job.run: no D1 binding DB: {e}");
            return;
        }
    };
    let daily = is_daily(scheduled_ms);
    // Subrequests used so far (see webhooks::SUBREQUESTS), starting with the JS gate's in
    // entry.mjs (webhooks::GATE_SUBREQUESTS); deliveries get what is left.
    let gate = webhooks::gate_used(daily);
    let published = webhooks::publish_job(&store, &scope).await;
    // Test builds: each job logs its own count (`crate::subrequests::lap`).
    crate::subrequests::lap(PUBLISH_JOB, published);
    let mut used = gate + published;
    // Owner notices for waiting comments, before deliveries so a notice goes out in this run.
    // Not on the daily slot: its budget is the daily jobs'; those comments go in the next run.
    if !daily && !webhooks::gate_says_none() {
        used += comment_jobs(env, &store, &scope).await;
    }
    if daily {
        used += daily_jobs(&store, &scope).await;
        // Installed themes' update indexes, right after the upkeep and in a share of its own: the
        // pre-render below takes every call it is left, and a pre-render is repeated every 10
        // minutes where this runs once a day (a run too short of calls skips it unmarked).
        let packages = crate::package_updates::daily(
            env,
            &store,
            &scope,
            scheduled_ms,
            u64::try_from(now_ms()).unwrap_or_default(),
            webhooks::SUBREQUESTS
                .saturating_sub(used)
                .min(crate::package_updates::MAX_CALLS),
        )
        .await;
        crate::subrequests::lap(PACKAGE_UPDATES_JOB, packages);
        used += packages;
        // After the daily upkeep, in what it left: salts live in R2, apart from D1's tables.
        let salts = rollup::salt_cleanup(env, &store, &scope, rollup::left(used)).await;
        crate::subrequests::lap(SALT_JOB, salts);
        used += salts;
    }
    // Before the deliveries, which take what is left: an install is one big run of calls.
    if is_auto_slot(scheduled_ms) {
        used += auto_updates(env, &store, &scope, used).await;
    }
    if rollup::in_window(scheduled_ms) {
        let rolled =
            rollup::rollup_job(env, &store, &scope, scheduled_ms, rollup::left(used)).await;
        crate::subrequests::lap(ROLLUP_JOB, rolled);
        used += rolled;
    }
    // Plugin server parts' events, in runs of their own: never the daily or the auto slot.
    if !daily && !is_auto_slot(scheduled_ms) {
        let now = now_ms();
        // Half of what is left: deliveries and the pre-render after it keep the rest.
        let left = webhooks::SUBREQUESTS.saturating_sub(used) / 2;
        let sent = crate::plugin_events::cron::run(env, &store, &scope, now, left).await;
        crate::subrequests::lap(PLUGIN_JOB, sent);
        used += sent;
    }
    let delivered = webhooks::deliver_job(
        env,
        &store,
        &scope,
        used,
        plumblog_webhook::MAX_PER_RUN,
        daily,
    )
    .await;
    crate::subrequests::lap(DELIVERY_JOB, delivered);
    used += delivered;
    // Last but one: a CPU cut-off then loses only this work, which the next run redoes.
    let pages = crate::pages::store_cron(
        env,
        &store,
        &scope,
        webhooks::SUBREQUESTS.saturating_sub(used),
    )
    .await;
    crate::subrequests::lap(PRERENDER_JOB, pages);
    used += pages;
    // Uploads in parts left unfinished a day ago: on the daily run, which the JS gate always lets
    // through, after the pre-render so it keeps its budget, in what is left (at most 8 uploads).
    // A pre-render that takes it all delays this a day; R2's own 7-day rule is the backstop.
    if daily {
        let uploads = crate::api::v1::media_upload::cleanup(
            env,
            &store,
            &scope,
            now_ms(),
            webhooks::SUBREQUESTS.saturating_sub(used),
        )
        .await;
        crate::subrequests::lap(UPLOADS_JOB, uploads);
        used += uploads;
    }
    used += updater_jobs(env, &store, &scope, scheduled_ms, daily, used).await;
    // Test builds: the calls this run made next to the jobs' own count (the gate's reserve
    // included), which tools/worker-test/r2cron.test.mjs and subreq.test.mjs hold to
    // webhooks::SUBREQUESTS after adding the gate's logged calls (at most `gate`).
    #[cfg(feature = "contract-tests")]
    console_log!(
        "{prefix} job.run subrequests counted={} budgeted={} gate={gate}",
        crate::subrequests::take(),
        used
    );
    #[cfg(not(feature = "contract-tests"))]
    let _ = used;
}

/// The daily upkeep: system log retention, delivery prune, expired sessions. Each repeats
/// its bounded delete while there is a backlog, within its share of the run's subrequests
/// (`webhooks::DAILY_JOBS`), and returns what it used, so deliveries get the rest. Returns
/// the subrequests used.
async fn daily_jobs(store: &D1Store, scope: &Scope) -> u32 {
    let prefix = scope.log_prefix();
    let report = |m: &str| console_error!("{m}");
    let now = worker::Date::now().as_millis();
    let retention = Retention::default();
    let used_retention = match retention_job(store, scope, retention, now, report).await {
        Ok(deleted) => {
            console_log!("{prefix} job.run {RETENTION_JOB} deleted={deleted}");
            retention.passes_for(deleted) + 1
        }
        Err(e) => {
            console_error!("{prefix} job.run {RETENTION_JOB} failed: {e}");
            webhooks::RETENTION_USED
        }
    };
    crate::subrequests::lap(RETENTION_JOB, used_retention);
    let now_i = i64::try_from(now).unwrap_or(i64::MAX);
    let used_prune = match prune_job(store, scope, now_i, report).await {
        Ok(deleted) => {
            console_log!("{prefix} job.run {PRUNE_JOB} deleted={deleted}");
            prune_passes(deleted) + 1
        }
        Err(e) => {
            console_error!("{prefix} job.run {PRUNE_JOB} failed: {e}");
            webhooks::PRUNE_USED
        }
    };
    crate::subrequests::lap(PRUNE_JOB, used_prune);
    match sessions_job(store, scope, now, report).await {
        Ok(deleted) => console_log!("{prefix} job.run {SESSIONS_JOB} deleted={deleted}"),
        Err(e) => console_error!("{prefix} job.run {SESSIONS_JOB} failed: {e}"),
    }
    crate::subrequests::lap(SESSIONS_JOB, webhooks::SESSIONS_USED);
    let used_anonymity = anonymity_job(store, scope, now).await;
    crate::subrequests::lap(SWEEP_JOB, used_anonymity);
    this_year_job(store, scope, now).await;
    crate::subrequests::lap(THIS_YEAR_JOB, webhooks::THIS_YEAR_USED);
    used_retention
        + used_prune
        + webhooks::SESSIONS_USED
        + used_anonymity
        + webhooks::THIS_YEAR_USED
}

/// Subject of the daily `this_year` write in the Worker log.
const THIS_YEAR_JOB: &str = "settings.this_year";

/// The year reader dates may drop (`plumblog_model::zone::settled_year`), stored for render:
/// one write that changes nothing on all but the two days a year it does. Pages never read
/// the clock, so cached pages and fresh ones agree on it.
async fn this_year_job(store: &D1Store, scope: &Scope, now: u64) {
    let prefix = scope.log_prefix();
    let ms = i64::try_from(now).unwrap_or(i64::MAX);
    let year = plumblog_model::zone::settled_year(ms / 1000);
    match store.put_this_year(year, ms).await {
        Ok(()) => console_log!("{prefix} job.run {THIS_YEAR_JOB} year={year:?}"),
        Err(e) => {
            console_error!("{prefix} job.run {THIS_YEAR_JOB} failed: {e}");
            record_failure(store, scope, THIS_YEAR_JOB, e.code, &[]).await;
        }
    }
}

/// Anonymity mode's daily sweep (docs/decisions/2026-12-05-anonymity-mode.md): each pass is
/// one batch gated on the setting, so while the mode is off it changes nothing and costs one
/// call. Only a failure reaches the system log (with its code); success is a Worker log line,
/// so a site with the mode off gets no daily entry. Returns the subrequests used.
async fn anonymity_job(store: &D1Store, scope: &Scope, now: u64) -> u32 {
    let prefix = scope.log_prefix();
    match anonymity::sweep(store, now).await {
        Ok(deleted) => {
            console_log!("{prefix} job.run {SWEEP_JOB} deleted={deleted}");
            anonymity::passes_for(deleted)
        }
        Err(e) => {
            console_error!("{prefix} job.run {SWEEP_JOB} failed: {e}");
            let event = scope
                .event(EventKind::ScheduledJob, now)
                .subject(SWEEP_JOB)
                .error(e.code);
            plumblog_syslog::record(store, event, |m| console_error!("{m}")).await;
            webhooks::ANONYMITY_USED
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every job the Worker logs as `job.run`: the one list of them. The admin's System log test
    /// (tools/admin-test/syslog.test.mjs) reads it to make each job's retry message known; a const
    /// elsewhere with JOB in its name is not a job unless it is here.
    const JOB_NAMES: &[&str] = &[
        NOTICE_JOB,
        MAIL_JOB,
        SUBSCRIBE_JOB,
        REPLY_JOB,
        EVENTS_JOB,
        AUTO_JOB,
        PUBLISH_JOB,
        PACKAGE_UPDATES_JOB,
        SALT_JOB,
        ROLLUP_JOB,
        PLUGIN_JOB,
        DELIVERY_JOB,
        PRERENDER_JOB,
        crate::pages::CLEANUP_JOB,
        UPLOADS_JOB,
        RETENTION_JOB,
        PRUNE_JOB,
        SESSIONS_JOB,
        SWEEP_JOB,
        THIS_YEAR_JOB,
        OLD_TOKEN_JOB,
    ];

    /// The `.rs` files under `dir`, walked at test time so a job timed in any file counts.
    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            panic!("cannot read {}", dir.display());
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }

    /// The names `subrequests::lap(...)` is called with in `src`, as (line, last path segment).
    fn lapped(src: &str) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        // Split so this test's own source does not match.
        let call = concat!("subrequests::", "lap(");
        for (i, line) in src.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for part in line.split(call).skip(1) {
                let arg = part.split([',', ')']).next().unwrap_or("").trim();
                out.push((i + 1, arg.rsplit("::").next().unwrap_or("").to_owned()));
            }
        }
        out
    }

    /// Each job timed with `subrequests::lap` anywhere in the Worker is a `*_JOB` const in
    /// [`JOB_NAMES`]; a literal, an unknown name or a duplicate in the list fails with where it is.
    #[test]
    fn every_lapped_job_is_named() {
        for (i, n) in JOB_NAMES.iter().enumerate() {
            assert!(!JOB_NAMES[..i].contains(n), "{n} twice in JOB_NAMES");
        }
        let jobs_rs = include_str!("jobs.rs");
        let start = jobs_rs.find("const JOB_NAMES").unwrap_or(0);
        let list = &jobs_rs[start..];
        let list = &list[..list.find("];").unwrap_or(0)];
        let listed = |id: &str| {
            list.lines()
                .any(|l| l.trim().trim_end_matches(',').rsplit("::").next() == Some(id))
        };
        let mut files = Vec::new();
        rust_files(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        let mut seen = 0;
        for f in &files {
            let src = std::fs::read_to_string(f).unwrap_or_default();
            for (line, id) in lapped(&src) {
                seen += 1;
                let upper =
                    !id.is_empty() && id.chars().all(|c| c.is_ascii_uppercase() || c == '_');
                assert!(
                    upper && id.ends_with("_JOB") && listed(&id),
                    "{}:{line}: timed as {id:?}, not a *_JOB const in JOB_NAMES",
                    f.display()
                );
            }
        }
        assert!(seen >= JOB_NAMES.len() - 2, "found only {seen} lap calls");
    }

    use super::is_daily;

    const MIN: f64 = 60_000.0;
    /// 2026-11-27T00:00:00Z.
    const DAY: f64 = 1_795_737_600_000.0;

    #[test]
    fn only_the_0310_run_is_daily() {
        let daily: Vec<f64> = (0..144)
            .map(|i| DAY + f64::from(i) * 10.0 * MIN)
            .filter(|t| is_daily(*t))
            .collect();
        assert_eq!(daily, [DAY + 190.0 * MIN], "exactly one */10 run a day");
        // A late start within the slot still counts; the next slot does not.
        assert!(is_daily(DAY + 199.0 * MIN + 59_000.0));
        assert!(!is_daily(DAY + 200.0 * MIN));
        assert!(!is_daily(DAY + 189.0 * MIN));
    }
}
