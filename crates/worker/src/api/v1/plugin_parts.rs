//! Server parts of plugins after a change to what is installed or switched on: when the running
//! set changed, the blog's jobs Worker is rebuilt, and a failure makes the caller undo the change
//! (decision 2026-12-13-plugin-worker). Also the facts the Plugins screen shows about a part.

use plumblog_model::package_auto;
use plumblog_model::package_store::PackageRef;
use plumblog_model::plan::Plan;
use plumblog_model::plugin_server::{PluginPlan, ServerManifest};
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_render::PluginServer;
use plumblog_store::SettingsStore;
use plumblog_syslog::EventKind;
use serde_json::json;
use worker::js_sys::Object;
use worker::wasm_bindgen::JsValue;

use super::Input;
use super::packages::{module, set};
use super::plugin_deploy::{Readiness, Remembered, can_deploy, deploy_jobs, lease_busy};
use crate::api::{Ctx, Principal};
use crate::cf_token;
use crate::lazy_js;
use crate::theme_runtime::{self as rt, ActiveTheme};

/// Rebuilds the jobs Worker after `name` changed, and says in the log what went into it. It
/// writes to Cloudflare, so it keeps the deploy route's rules (decision
/// 2026-12-13-admin-switch-gates-sessions): a session needs the admin's update switch, and only a
/// session may use the remembered token. `carry`: as [`deploy_jobs`] has it.
///
/// # Errors
/// `update.admin_disabled`, or the deploy's `update.*` code.
pub(super) async fn deploy(
    ctx: &Ctx,
    p: &Principal,
    name: &str,
    token: Option<&str>,
    carry: Option<&PackageRef>,
) -> Result<()> {
    if matches!(p, Principal::Session { .. }) && !super::update::admin_updates_on(ctx).await? {
        return Err(super::update::admin_disabled());
    }
    let done = deploy_jobs(&ctx.env, token, Remembered::for_principal(p), carry).await?;
    let parts: Vec<String> = done
        .parts
        .iter()
        .map(|p| format!("{}@{}", p.name, p.version))
        .collect();
    let skipped: Vec<String> = done
        .skipped
        .iter()
        .map(|s| format!("{}:{}", s.name, s.reason))
        .collect();
    worker::console_log!(
        "plugin.deployed id={name} parts={} skipped={} created={}",
        parts.join(","),
        skipped.join(","),
        done.created
    );
    Ok(())
}

/// Whether the blog has no jobs Worker yet: the next install makes it.
pub(super) fn first_deploy(ctx: &Ctx) -> bool {
    can_deploy(&ctx.env) == Readiness::NoJobsYet
}

/// The Cloudflare token pasted for this change: by the owner in the admin, or an API token's own.
pub(super) fn token(input: &Input) -> Option<&str> {
    input.str("token").filter(|t| !t.is_empty())
}

/// The server part of `name` that the jobs Worker would run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Running {
    version: String,
    paid: bool,
}

/// What `name` was before a change: the version in use and its running server part.
pub(super) struct Before {
    pub(super) version: Option<String>,
    /// Switched on (a row in `plugins` with `enabled`).
    on: bool,
    running: Option<Running>,
}

/// The loaded theme with the plugins as the site names them now.
async fn theme(ctx: &Ctx) -> Result<ActiveTheme> {
    crate::theme_package::prepare(&ctx.env, &ctx.store).await;
    rt::current().map_err(|e| {
        Error::new(
            ErrorCode::Internal,
            format!("the theme did not load: {}", e.detail),
        )
    })
}

pub(super) async fn before(ctx: &Ctx, name: &str) -> Result<Before> {
    let theme = theme(ctx).await?;
    let version = theme
        .plugin_meta("en")
        .into_iter()
        .find(|m| m.name == name)
        .map(|m| m.version);
    let on = ctx
        .store
        .list_plugins()
        .await?
        .iter()
        .any(|s| s.id == name && s.enabled);
    let running = theme
        .plugin_server(name)
        .filter(|p| on && p.usable)
        .zip(version.clone())
        .map(|(p, version)| Running {
            version,
            paid: p.declared.is_some_and(|m| m.plan == PluginPlan::Paid),
        });
    Ok(Before {
        version,
        on,
        running,
    })
}

/// Rebuilds the jobs Worker when the running server part of `name` is not what it was.
///
/// # Errors
/// A Paid-only part on the Free plan, or a failed rebuild: the caller undoes its change.
pub(super) async fn apply(
    ctx: &Ctx,
    p: &Principal,
    name: &str,
    was: &Before,
    token: Option<&str>,
) -> Result<()> {
    let now = self::before(ctx, name).await?.running;
    if now == was.running {
        return Ok(());
    }
    if now.is_some_and(|r| r.paid) && ctx.plan().await == Plan::Free {
        return Err(plan_refusal(name));
    }
    deploy(ctx, p, name, token, None).await
}

/// Refuses switching `name` on (`update.run_busy`, nothing written) while another deploy holds
/// the updater's lease and this switch would redeploy: that deploy could read the flag, then
/// this one's refused deploy would undo it (`lease_busy`).
///
/// # Errors
/// `update.run_busy`, or the lease's read error.
pub(super) async fn refuse_if_busy(ctx: &Ctx, name: &str, was: &Before) -> Result<()> {
    let usable = theme(ctx)
        .await?
        .plugin_server(name)
        .is_some_and(|p| p.usable);
    if usable && was.running.is_none() && lease_busy(&ctx.env, ctx.now).await? {
        return Err(Error::new(
            ErrorCode::UpdateRunBusy,
            format!("plugin {name}: another deploy is running; nothing changed, try again"),
        ));
    }
    Ok(())
}

/// Whether the scheduled run must leave the update of plugin package `id` to `version` for the
/// owner's click, before it downloads anything: its background part is switched on, so the update
/// redeploys the plugin Worker, and no Cloudflare token is stored to do that with; or a run already
/// tried that redeploy and it failed (`held_token`: a token without a needed permission, say). A
/// plugin that is off redeploys nothing, so an earlier mark does not hold it.
///
/// # Errors
/// A failed read of the theme or the plugin list.
pub(super) async fn needs_click(ctx: &Ctx, id: &str, version: &str) -> Result<bool> {
    let name = id.split_once('/').map_or(id, |(_, n)| n);
    let now = before(ctx, name).await?;
    if !now.on {
        return Ok(false);
    }
    if now.running.is_some() && cf_token::remembered(&ctx.env).is_none() {
        return Ok(true);
    }
    let held = ctx.store.get_setting(package_auto::HELD_SETTING).await?;
    Ok(package_auto::held_token(held.as_deref(), id, version))
}

/// A Paid-only server part on the Free plan.
pub(super) fn plan_refusal(name: &str) -> Error {
    Error::new(
        ErrorCode::PluginNeedsPaid,
        format!("plugin {name}: its server part needs the Workers Paid plan"),
    )
}

/// Whether switching `name` on must be refused for the plan.
pub(super) async fn locked(ctx: &Ctx, name: &str) -> Result<bool> {
    let paid = theme(ctx)
        .await?
        .plugin_server(name)
        .is_some_and(|p| p.declared.is_some_and(|m| m.plan == PluginPlan::Paid));
    Ok(paid && ctx.plan().await == Plan::Free)
}

/// A server part as the plugin list shows it.
pub(super) fn facts(part: &PluginServer<'_>, free: bool, first: bool) -> String {
    let m = part.declared;
    let paid = m.is_some_and(|m| m.plan == PluginPlan::Paid);
    let problem = (!part.usable).then(|| match m {
        Some(m) if m.speaks().is_none() => "api",
        _ => "invalid",
    });
    json!({
        "events": m.map(ServerManifest::events).unwrap_or_default(),
        "hosts": m.map(|m| m.hosts.clone()).unwrap_or_default(),
        "permissions": m.map(ServerManifest::permissions).unwrap_or_default(),
        "plan": if paid { "paid" } else { "free" },
        "browser_hosts": part.browser_hosts,
        "locked": (paid && free).then_some("plan"),
        "problem": problem,
        "first": first,
    })
    .to_string()
}

/// A plugin package about to be switched to another version, and what it was.
pub(super) struct Use {
    id: String,
    name: String,
    before: Before,
}

/// Looked at before a Use or an update changes which version of package `id` runs.
pub(super) async fn watch(ctx: &Ctx, id: &str) -> Result<Use> {
    let name = id.split_once('/').map_or(id, |(_, n)| n).to_owned();
    let before = before(ctx, &name).await?;
    Ok(Use {
        id: id.to_owned(),
        name,
        before,
    })
}

/// After the module made the change (`out`, its answer): rebuilds the jobs Worker.
///
/// # Errors
/// The rebuild's failure, with what was in use before put back.
pub(super) async fn settle(
    ctx: &Ctx,
    p: &Principal,
    watched: Option<Use>,
    out: &JsValue,
    token: Option<&str>,
) -> Result<()> {
    let Some(u) = watched else { return Ok(()) };
    if lazy_js::field(out, "error").is_string() {
        return Ok(());
    }
    let Err(error) = apply(ctx, p, &u.name, &u.before, token).await else {
        return Ok(());
    };
    // A change that left no background part running (a stop, or a version without one) stands:
    // the blog sends no event to a part that is not running, so stopping always works, even
    // while Cloudflare is down (decision 2026-12-14-plugin-off-always-works).
    if before(ctx, &u.name)
        .await
        .is_ok_and(|now| now.running.is_none())
    {
        off_kept(ctx, p, &u.id, "plugin.activate", &error).await;
        return Ok(());
    }
    Err(undo_use(ctx, p, &u.id, u.before, error).await)
}

/// A change that stopped `id`'s background part whose redeploy failed: kept, and said so. The
/// plugin Worker still holds its code, but gets no event for it; the next deploy drops it.
pub(super) async fn off_kept(ctx: &Ctx, p: &Principal, id: &str, action: &str, error: &Error) {
    worker::console_warn!(
        "plugin.off_redeploy_failed id={id} error={} kept=off",
        error.detail
    );
    ctx.syslog(
        p.event(ctx, EventKind::PluginChanged)
            .subject(id)
            .field("action", action)
            .field("step", "deploy")
            .field(
                "undo",
                "never: off stands; no event is sent to it, the next deploy drops its code",
            )
            .error(error.code),
    )
    .await;
}

/// Puts back what was in use before a Use or an update of package `id` whose rebuild failed;
/// answers `error`, the failure to report.
async fn undo_use(ctx: &Ctx, p: &Principal, id: &str, was: Before, error: Error) -> Error {
    let json = Object::new();
    set(&json, "id", &id.into());
    if let Some(version) = was.version {
        set(&json, "version", &version.into());
        // The version the owner already ran: its outside hosts were accepted then.
        set(&json, "restore", &true.into());
    } else {
        set(&json, "off", &true.into());
    }
    let handed = Object::new();
    set(&handed, "route", &"plugin_activate".into());
    set(&handed, "params", &Object::new());
    set(&handed, "json", &json);
    let undo = match module(ctx, &handed, None).await {
        Ok(out) if lazy_js::field(&out, "error").is_string() => {
            format!("failed: {:?}", lazy_js::field(&out, "error").as_string())
        }
        Ok(_) => "undone".to_owned(),
        Err(e) => format!("failed: {}", e.detail),
    };
    worker::console_error!(
        "plugin.deploy_failed id={id} error={} undo={undo}",
        error.detail
    );
    ctx.syslog(
        p.event(ctx, EventKind::PluginChanged)
            .subject(id)
            .field("action", "plugin.activate")
            .field("step", "deploy")
            .field("undo", &undo)
            .error(error.code),
    )
    .await;
    error
}
