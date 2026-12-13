//! Automatic updates of the packages the owner switched them on for (decision
//! 2026-12-11-package-auto-update).
//!
//! Its own step of the run right after the daily check's (`jobs::is_auto_slot`, 03:20 UTC), not
//! part of the check: the check's budget is a few calls, an install is some thirty. It installs
//! what the check cached (never one address of its own) through the same function as the admin's
//! Update button (`install_auto`), so a patch of the version in place, from the pinned author key,
//! with no new outside host or permission, installs; anything else is left for a click (one that
//! asks for more is listed as `held`). A theme goes through
//! the smoke render and its switch back too. One package at most per run, every outcome that
//! changed or tried to change something is one system log line.

use plumblog_model::ErrorCode;
use plumblog_model::package_auto::{self, HELD_SETTING, SETTING};
use plumblog_model::package_store::PackageKind;
use plumblog_store::SettingsStore;
use plumblog_syslog::{EventKind, Scope};
use worker::{Env, console_error, console_log};

use crate::api::v1::package_update::{Auto, install_auto};
use crate::api::{Ctx, Principal};
use crate::d1::D1Store;

/// The job's name in the subrequest log.
pub const AUTO_JOB: &str = "package_updates.auto";
/// Calls one install can make (a theme's, with the smoke render; measured 26 to 27 in
/// `package-auto-update.test.mjs`, which holds every run to these budgets).
const INSTALL_CALLS: u32 = 36;
/// Calls a candidate that turns out to be a manual update costs (measured: 2).
const PROBE_CALLS: u32 = 3;
/// Calls a refused attempt costs, at most (measured: 3 to 4; it stops before anything is stored).
const REFUSED_CALLS: u32 = 8;
/// Below this many spare calls the step does not start.
pub const MIN_LEFT: u32 = INSTALL_CALLS + 1;
/// Longest `detail` the log keeps.
const MAX_DETAIL: usize = 300;

/// The step, given `left` subrequests; returns the calls it counted.
pub async fn run(env: &Env, store: &D1Store, scope: &Scope, left: u32) -> u32 {
    let prefix = scope.log_prefix();
    if left < MIN_LEFT {
        console_log!("{prefix} package_updates.auto skipped budget left={left}");
        return 0;
    }
    let stored = match store.get_setting(SETTING).await {
        Ok(v) => v,
        Err(e) => {
            console_error!("{prefix} package_updates.auto: reading {SETTING}: {e}");
            return 1;
        }
    };
    let entries = stored
        .as_deref()
        .and_then(package_auto::parse)
        .unwrap_or_default();
    let mut used = 1;
    if entries.is_empty() {
        return used;
    }
    let (Ok(crypto), Ok(db)) = (crate::webcrypto::WebCrypto::new(), env.d1("DB")) else {
        console_error!("{prefix} package_updates.auto: no WebCrypto or D1 binding");
        return used;
    };
    let ctx = Ctx {
        store: D1Store::new(db),
        crypto,
        env: env.clone(),
        now: i64::try_from(worker::Date::now().as_millis()).unwrap_or(0),
        request_id: scope.request_id().clone(),
        ip: None,
        request_origin: String::new(),
        device: None,
        write_day: std::cell::RefCell::default(),
        plan: std::cell::Cell::default(),
    };
    for entry in entries {
        if left.saturating_sub(used) < INSTALL_CALLS {
            console_log!("{prefix} package_updates.auto stopped budget");
            break;
        }
        let Some((kind, id)) = entry
            .split_once(':')
            .and_then(|(k, id)| Some((PackageKind::parse(k)?, id)))
        else {
            continue;
        };
        match install_auto(&ctx, &Principal::Auto, kind, id).await {
            Auto::Manual => used += PROBE_CALLS,
            Auto::Refused { error: e, version } => {
                used += REFUSED_CALLS;
                if e.code == ErrorCode::PackageHostsAdded {
                    hold(&ctx, kind, id, &version).await;
                }
                console_error!(
                    "{prefix} package_updates.auto refused id={entry} why={}",
                    e.code.as_str()
                );
                record(
                    &ctx,
                    kind,
                    id,
                    "auto_update_refused",
                    Some(e.code),
                    &e.to_string(),
                )
                .await;
            }
            Auto::Installed {
                from,
                version,
                reverted,
            } => {
                used += INSTALL_CALLS;
                let how = if reverted { "reverted" } else { "installed" };
                console_log!(
                    "{prefix} package_updates.auto {how} id={entry} from={from} version={version}"
                );
                let said = format!("{from} -> {version}, {how}");
                record(&ctx, kind, id, "auto_update", None, &said).await;
                // One install per run: the next waits for tomorrow's.
                break;
            }
        }
    }
    used
}

/// Remembers the version that waits for the owner's yes, for the list's `held`. Written only
/// when it changes: the same refusal comes back every day, and a settings write rolls pages over.
async fn hold(ctx: &Ctx, kind: PackageKind, id: &str, version: &str) {
    let stored = match ctx.store.get_setting(HELD_SETTING).await {
        Ok(v) => v,
        Err(e) => return console_error!("package_updates.hold_unread id={id} detail={}", e.detail),
    };
    let new = package_auto::hold(stored.as_deref(), kind, id, version);
    if stored.as_deref() == Some(new.as_str()) {
        return;
    }
    if let Err(e) = ctx.store.put_setting(HELD_SETTING, &new, ctx.now).await {
        console_error!("package_updates.hold_failed id={id} detail={}", e.detail);
    }
}

/// One system log line: `theme.changed` or `plugin.changed`, `via=auto`, the action, and with an
/// error code for a refusal (a warning).
async fn record(
    ctx: &Ctx,
    kind: PackageKind,
    id: &str,
    action: &str,
    code: Option<ErrorCode>,
    detail: &str,
) {
    let event_kind = match kind {
        PackageKind::Theme => EventKind::ThemeChanged,
        PackageKind::Plugin => EventKind::PluginChanged,
    };
    let mut e = Principal::Auto.event(ctx, event_kind).subject(id);
    if let Some(code) = code {
        e = e.error(code);
    }
    let detail: String = detail.chars().take(MAX_DETAIL).collect();
    ctx.syslog(e.field("action", action).field("detail", &detail))
        .await;
}
