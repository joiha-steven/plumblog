//! The cron's plugin step: `install`, `hourly` and `daily` for each switched-on part, in runs of
//! their own (never the daily upkeep's or the automatic updates' slot), at most
//! `MAX_DISPATCHES_PER_RUN` events a run. The JS gate (`entry.mjs` `due`) wakes the wasm for
//! this only when a part's slot is due, an install retry is due, or the plugin set changed since
//! the last plan (`plugin_dispatch_key`, never moved by a post or comment write), or a scheduled
//! post's `post.published` waits (`plugin_pending`): a blog without server parts loads no wasm
//! for it.

use std::collections::BTreeMap;

use plumblog_syslog::Scope;
use worker::{Env, console_error};

use super::plan::{self, Slot};
use super::send::{self, Sender};
use super::{log, parts, pending, rpc, store};
use crate::d1::D1Store;

/// The job name in logs and `crate::subrequests`.
pub const PLUGIN_JOB: &str = "plugin.events";

/// Runs the step at `now`; returns the calls it may have made (counted high).
pub async fn run(env: &Env, store: &D1Store, scope: &Scope, now: i64, left: u32) -> u32 {
    let Some(jobs) = rpc::binding(env) else {
        return 0;
    };
    match step(env, store, scope, jobs, now, left).await {
        Ok(used) => used,
        Err(e) => {
            console_error!("{} {PLUGIN_JOB}: {e}", scope.log_prefix());
            crate::jobs::record_failure(store, scope, PLUGIN_JOB, e.code, &[]).await;
            4
        }
    }
}

async fn step(
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    jobs: worker::wasm_bindgen::JsValue,
    now: i64,
    left: u32,
) -> plumblog_model::Result<u32> {
    let (parts, key, read) = parts::switched_on(env, store).await?;
    let slots = store::slots(store).await?;
    let mut used = read + 1;
    if parts.is_empty() {
        store::save_slots(store, &[], &key).await?;
        return Ok(used + 1);
    }
    let (hour, day) = plan::hour_and_day(now);
    let advance = |s: Slot| Slot {
        hourly_at: hour,
        daily_at: day,
        ..s
    };
    let slot = |name: &str| slots.get(name).copied().unwrap_or_default();
    used += 1;
    let info = match rpc::info(&jobs).await {
        Ok(info) => info,
        Err(why) => {
            // Missed hours are not replayed: every slot moves on, and one line says why.
            send::info_failed(store, scope, why).await;
            // Waiting posts stay for a later run, up to a day.
            store::drop_pending(store, &[], pending::STALE_MS).await?;
            let rows: Vec<_> = parts
                .iter()
                .map(|p| (p.name.clone(), advance(slot(&p.name))))
                .collect();
            store::save_slots(store, &rows, &key).await?;
            return Ok(used + 3);
        }
    };
    let installed: BTreeMap<String, String> = info
        .plugins
        .into_iter()
        .filter_map(|p| p.installed.map(|v| (p.name, v)))
        .collect();
    let urls = crate::pages::post_urls(store).await;
    used += 1;
    let Some(site) = send::site(&urls) else {
        return Ok(used);
    };
    let sender = Sender {
        env,
        store,
        scope,
        jobs,
        urls,
        site,
        // The slots' save at the end keeps one.
        left: std::cell::Cell::new(left.saturating_sub(used + 1)),
    };
    // Scheduled posts first: they are news, and they take their share of the cap.
    let (taken, spent) = pending::send(&sender, &parts, &installed, now).await?;
    used += spent;
    let planned = plan::cron(&parts, &installed, &slots, now, taken);
    let mut rows: BTreeMap<String, Slot> = parts
        .iter()
        .map(|p| (p.name.clone(), slot(&p.name)))
        .collect();
    for &i in &planned.advanced {
        if let Some(r) = rows.get_mut(&parts[i].name) {
            *r = advance(*r);
        }
    }
    for p in planned.send {
        let part = &parts[p.part];
        let install = matches!(
            p.body,
            plumblog_model::plugin_server::EventBody::Install { .. }
        );
        let (worked, cost) = sender.one(part, p.body, now).await;
        if cost == 0 {
            // Out of calls: this part and the rest keep their slots and go first next run.
            if let Some(r) = rows.get_mut(&part.name) {
                *r = slot(&part.name);
            }
            continue;
        }
        used += cost;
        if install && let Some(r) = rows.get_mut(&part.name) {
            let (next, line) = plan::after_install(*r, worked, now);
            if line && worked {
                log::changed(store, scope, &part.name, "installed", &part.version).await;
            } else if line {
                let n = next.install_failures;
                log::install_failed(store, scope, &part.name, &part.version, "plugin.install", n)
                    .await;
            }
            *r = next;
        }
    }
    let rows: Vec<(String, Slot)> = rows.into_iter().collect();
    store::save_slots(store, &rows, &key).await?;
    Ok(used + 1)
}
