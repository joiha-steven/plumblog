//! Which events go to which server part, decided without I/O so it is tested natively
//! (docs/architecture/plugin-server.md, "Events v1"). The cron run and the save path feed it what
//! they read (the parts switched on, the plugin Worker's install state, `plugin_dispatch` rows).

use std::collections::BTreeMap;

use plumblog_model::plugin_server::{
    EventBody, EventKind, INSTALL_BACKOFF_MS, MAX_DISPATCHES_PER_RUN, MAX_INSTALL_RETRIES_PER_RUN,
    ServerManifest,
};

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// The installed version of each part `info` names, by name. Inserted one by one: `collect`
/// into a map sorts first, one more copy of the sort in the Worker.
pub fn installed(
    plugins: Vec<plumblog_model::plugin_server::BundledPlugin>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for p in plugins {
        if let Some(v) = p.installed {
            out.insert(p.name, v);
        }
    }
    out
}

/// One switched-on server part.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub version: String,
    pub manifest: ServerManifest,
}

impl Part {
    /// The contract number spoken to it, or `None` when it shares none with this core.
    #[must_use]
    pub fn speaks(&self) -> Option<u32> {
        self.manifest.speaks()
    }
}

/// A `plugin_dispatch` row: the last `hourly`/`daily` slot handled and the install backoff.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub hourly_at: i64,
    pub daily_at: i64,
    pub install_failures: u32,
    pub install_next_at: i64,
}

/// One event to send in this cron run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    /// Index into the parts given to [`cron`].
    pub part: usize,
    pub body: EventBody,
}

/// What a cron run does: the events to send and each part's row afterwards (before the
/// install outcomes, which [`after_install`] folds in).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CronPlan {
    pub send: Vec<Planned>,
    /// Parts whose slots move to this hour and day: every part not cut by the cap.
    pub advanced: Vec<usize>,
}

/// The start of the UTC hour and day of `now`.
#[must_use]
pub const fn hour_and_day(now: i64) -> (i64, i64) {
    (now - now.rem_euclid(HOUR_MS), now - now.rem_euclid(DAY_MS))
}

/// Whether `part` still needs `install`: the plugin Worker has no record of its version.
fn needs_install(part: &Part, installed: Option<&str>) -> bool {
    installed != Some(part.version.as_str())
}

/// This run's events, oldest slot first, at most [`MAX_DISPATCHES_PER_RUN`] less the `taken`
/// already sent this run (scheduled posts' `post.published`, `pending`) and
/// [`MAX_INSTALL_RETRIES_PER_RUN`] install retries. A part not yet installed gets `install` (when
/// its backoff allows) and nothing else. A part cut by the cap keeps its old slot, so it goes
/// first next run; missed hours are not replayed.
#[must_use]
pub fn cron(
    parts: &[Part],
    installed: &BTreeMap<String, String>,
    slots: &BTreeMap<String, Slot>,
    now: i64,
    taken: usize,
) -> CronPlan {
    let (hour, day) = hour_and_day(now);
    let slot = |p: &Part| slots.get(&p.name).copied().unwrap_or_default();
    let mut order: Vec<usize> = (0..parts.len()).collect();
    // A handful of parts: an insertion sort, not one more copy of the slice sort in the Worker.
    for n in 1..order.len() {
        let mut j = n;
        while j > 0 && {
            let (a, b) = (&parts[order[j - 1]], &parts[order[j]]);
            (slot(a).hourly_at, &a.name) > (slot(b).hourly_at, &b.name)
        } {
            order.swap(j - 1, j);
            j -= 1;
        }
    }
    let mut plan = CronPlan::default();
    let mut retries = 0;
    for i in order {
        let part = &parts[i];
        if part.speaks().is_none() {
            continue;
        }
        let s = slot(part);
        let mut events = Vec::new();
        let mut retry = false;
        if needs_install(part, installed.get(&part.name).map(String::as_str)) {
            if s.install_next_at <= now {
                retry = s.install_failures > 0;
                events.push(EventBody::Install {
                    version: part.version.clone(),
                });
            }
        } else {
            if s.daily_at < day && part.manifest.wants(EventKind::Daily) {
                events.push(EventBody::Daily);
            }
            if s.hourly_at < hour && part.manifest.wants(EventKind::Hourly) {
                events.push(EventBody::Hourly);
            }
        }
        let room = (MAX_DISPATCHES_PER_RUN as usize).saturating_sub(taken + plan.send.len());
        if events.len() > room || (retry && retries >= MAX_INSTALL_RETRIES_PER_RUN) {
            continue;
        }
        retries += u32::from(retry);
        plan.advanced.push(i);
        plan.send
            .extend(events.into_iter().map(|body| Planned { part: i, body }));
    }
    plan
}

/// The row after an `install` that `worked` or not, at `now`; and whether the System log gets a
/// line: the first failure of a streak, or the success that ends one.
#[must_use]
pub fn after_install(before: Slot, worked: bool, now: i64) -> (Slot, bool) {
    if worked {
        let logged = before.install_failures > 0;
        let row = Slot {
            install_failures: 0,
            install_next_at: 0,
            ..before
        };
        return (row, logged);
    }
    let failures = before.install_failures.saturating_add(1);
    let step = usize::try_from(failures - 1)
        .unwrap_or(usize::MAX)
        .min(INSTALL_BACKOFF_MS.len() - 1);
    let row = Slot {
        install_failures: failures,
        install_next_at: now + INSTALL_BACKOFF_MS[step],
        ..before
    };
    (row, before.install_failures == 0)
}

/// The parts a save's event goes to: installed at their current version, speaking the contract,
/// and wanting `kind` (`comment.approved` only with `comments.read`, `ServerManifest::wants`).
#[must_use]
pub fn on_save<'a>(
    parts: &'a [Part],
    installed: &BTreeMap<String, String>,
    kind: EventKind,
) -> Vec<&'a Part> {
    parts
        .iter()
        .filter(|p| p.speaks().is_some())
        .filter(|p| !needs_install(p, installed.get(&p.name).map(String::as_str)))
        .filter(|p| p.manifest.wants(kind))
        .collect()
}

/// A stable id per event, so a resent one can be skipped: the kind, the plugin and what makes
/// this event itself (the hour, the version, the post's save, the comment).
#[must_use]
pub fn event_id(plugin: &str, body: &EventBody, now: i64) -> String {
    let (hour, day) = hour_and_day(now);
    let what = match body {
        EventBody::Install { version } => version.clone(),
        EventBody::Uninstall => now.to_string(),
        EventBody::Hourly => hour.to_string(),
        EventBody::Daily => day.to_string(),
        EventBody::PostPublished { post } | EventBody::PostUpdated { post } => {
            format!("{}.{}", post.id, post.updated_at)
        }
        EventBody::CommentApproved { comment } => comment.id.to_string(),
    };
    format!("{}:{plugin}:{what}", body.kind().as_str())
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
