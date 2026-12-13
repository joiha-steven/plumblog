//! `GET /api/v1/plugins` and `PUT /api/v1/plugins/:id`: the plugin list and switching one on or off, with the marker that survives a half-done switch.

use super::super::plugin_parts;
use super::{
    Ctx, Error, ErrorCode, EventKind, Input, Out, Permission, PluginMeta, PluginState, Principal,
    Reply, Result, SettingsStore, changed, object, owner_name, pause,
};
use plumblog_model::plan::Plan;

/// One row of `GET /api/v1/plugins`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PluginRow {
    pub(super) name: String,
    pub(super) meta: Option<PluginMeta>,
    pub(super) state: Option<PluginState>,
    /// Worker bindings its plugin.toml `requires` that this deployment lacks; with any, the
    /// plugin is not active even when enabled (the admin says to redeploy).
    pub(super) missing: Vec<String>,
    /// Its server part as JSON ([`plugin_parts::facts`]), for a plugin that has one.
    pub(super) server: Option<String>,
}

/// Every bundled plugin with its stored state (none: disabled), then stored states of
/// plugins that are no longer bundled. Each group is ordered by name.
pub(super) fn merge_plugins(
    bundled: Vec<PluginMeta>,
    mut stored: Vec<PluginState>,
) -> Vec<PluginRow> {
    stored.sort_by(|a, b| a.id.cmp(&b.id));
    let mut rows: Vec<PluginRow> = bundled
        .into_iter()
        .map(|m| PluginRow {
            name: m.name.clone(),
            state: stored
                .iter()
                .position(|s| s.id == m.name)
                .map(|i| stored.remove(i)),
            meta: Some(m),
            missing: Vec::new(),
            server: None,
        })
        .collect();
    rows.extend(stored.into_iter().map(|s| PluginRow {
        name: s.id.clone(),
        meta: None,
        state: Some(s),
        missing: Vec::new(),
        server: None,
    }));
    rows
}

impl PluginRow {
    pub(super) fn json(&self) -> String {
        let opt = |v: Option<&String>| v.cloned().map_or(Out::Null, Out::Str);
        let meta = self.meta.as_ref();
        let state = self.state.as_ref();
        object(&[
            ("name", Out::Str(self.name.clone())),
            ("title", opt(meta.and_then(|m| m.title.as_ref()))),
            ("version", opt(meta.map(|m| &m.version))),
            (
                "description",
                opt(meta.and_then(|m| m.description.as_ref())),
            ),
            ("author", opt(meta.and_then(|m| m.author.as_ref()))),
            ("enabled", Out::Bool(state.is_some_and(|s| s.enabled))),
            (
                "disabled_reason",
                opt(state.and_then(|s| s.disabled_reason.as_ref())),
            ),
            (
                "updated_at",
                state.map_or(Out::Null, |s| Out::Int(s.updated_at)),
            ),
            ("available", Out::Bool(meta.is_some())),
            // Binding names are A-Z, 0-9 and _ (checked at load): nothing to escape.
            (
                "missing",
                Out::Raw(format!(
                    "[{}]",
                    self.missing
                        .iter()
                        .map(|b| format!("\"{b}\""))
                        .collect::<Vec<_>>()
                        .join(",")
                )),
            ),
            ("server", self.server.clone().map_or(Out::Null, Out::Raw)),
        ])
    }
}

/// `GET /api/v1/plugins`: every bundled plugin, switched on or not, with its metadata in
/// `?lang=`, then stored states whose plugin is gone (`available: false`).
pub async fn plugins(ctx: &Ctx, input: &Input) -> Result<Reply> {
    use crate::theme_runtime as rt;
    crate::theme_package::prepare(&ctx.env, &ctx.store).await;
    let theme = rt::current().map_err(|e| {
        Error::new(
            ErrorCode::Internal,
            format!("the theme did not load: {}", e.detail),
        )
    })?;
    let bundled = theme.plugin_meta(input.str("lang").unwrap_or("en"));
    let mut rows = merge_plugins(bundled, ctx.store.list_plugins().await?);
    let free = ctx.plan().await == Plan::Free;
    let first = plugin_parts::first_deploy(ctx).await;
    for row in &mut rows {
        row.missing = rt::missing(theme.plugin_requires(&row.name));
        row.server = theme
            .plugin_server(&row.name)
            .map(|s| plugin_parts::facts(&s, free, first));
    }
    let items: Vec<String> = rows.iter().map(PluginRow::json).collect();
    Ok(Reply::json(
        200,
        object(&[("plugins", Out::Raw(format!("[{}]", items.join(","))))]),
    ))
}

/// `PUT /api/v1/plugins/<name>`: enable or disable; clears an automatic disable's reason.
/// Only a bundled plugin can be enabled; a stored state of a removed one can still be
/// switched off.
pub async fn plugin_put(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    use crate::theme_runtime as rt;
    p.require(Permission::ManagePlugins)?;
    let n = owner_name(input)?;
    let enabled = input.bool("enabled").unwrap_or(false);
    let token = plugin_parts::token(p, input)?;
    // Loads the theme, too: both directions weigh the plugin's server part below.
    let before = plugin_parts::before(ctx, n).await?;
    if enabled {
        if plugin_parts::locked(ctx, n).await? {
            return Err(plugin_parts::plan_refusal(n));
        }
        let bundled = rt::current().is_ok_and(|t| t.plugin_names().contains(&n));
        if !bundled {
            return Err(Error::new(
                ErrorCode::NotFound,
                format!("no installed plugin named {n}"),
            )
            .at("name"));
        }
    }
    let state = PluginState {
        id: n.to_owned(),
        enabled,
        disabled_reason: None,
        updated_at: ctx.now,
    };
    // The R2 marker mirrors the state for code that never reads D1 (the stats hit endpoint).
    // Ordered so a failure leaves at worst "on in D1, off in R2": a beacon may render while
    // the endpoint refuses, never the endpoint counting for a plugin that is off. A failure
    // before anything changed just returns; later ones: `failed_enable`, `failed_disable`.
    if enabled {
        // What a failed enable puts back, if D1 still holds this request's write.
        let was = ctx
            .store
            .list_plugins()
            .await?
            .into_iter()
            .find(|s| s.id == n);
        let written = ctx.store.toggle_plugin(&state).await?;
        pause(ctx, "enable:before_marker").await;
        // Then the marker converges on D1 whatever toggle overlaps this one (`converge`).
        if let Err(f) = converge(ctx, n, true).await {
            return Err(failed_enable(ctx, p, n, was, written, f).await);
        }
        if let Err(error) = plugin_parts::apply(ctx, n, &before, token).await {
            let f = Failed {
                step: "deploy",
                error,
            };
            return Err(failed_enable(ctx, p, n, was, written, f).await);
        }
    } else {
        marker(ctx, n, false).await?;
        pause(ctx, "disable:before_d1").await;
        let written = ctx.store.toggle_plugin(&state).await?;
        pause(ctx, "disable:before_marker").await;
        if let Err(f) = converge(ctx, n, false).await {
            failed_disable(ctx, p, n, f).await?;
        }
        if let Err(error) = plugin_parts::apply(ctx, n, &before, token).await {
            return Err(undo_disable(ctx, p, n, written, error).await);
        }
    }
    let action = if enabled {
        "plugin.enable"
    } else {
        "plugin.disable"
    };
    changed(ctx, p, action, n).await;
    Ok(Reply::empty())
}

/// A step of `converge` that failed, and why.
pub(super) struct Failed {
    step: &'static str,
    error: Error,
}

/// An enable whose D1 write landed but whose marker did not converge. The marker is deleted
/// (the safe direction), then the enable is undone only while D1 still holds this request's
/// own write (`enabled = 1` and the `updated_at` it stored, unique per row: `toggle_plugin`),
/// so it never turns off a plugin another request has just enabled with a 204. Either way the
/// marker then converges on what D1 says. One log line and one system log entry; returns the
/// error to answer (503 `plugin.marker_failed`: the admin re-reads the row).
pub(super) async fn failed_enable(
    ctx: &Ctx,
    p: &Principal,
    id: &str,
    was: Option<PluginState>,
    written: i64,
    f: Failed,
) -> Error {
    let cleanup = outcome(cleanup(ctx, id, "enable:cleanup").await);
    let back = PluginState {
        id: id.to_owned(),
        enabled: was.as_ref().is_some_and(|s| s.enabled),
        disabled_reason: was.and_then(|s| s.disabled_reason),
        updated_at: ctx.now,
    };
    let undone = match fail_at(ctx, "enable:undo").await {
        Ok(()) => ctx.store.undo_enable(&back, written).await,
        Err(e) => Err(e),
    };
    let undo = match undone {
        Ok(true) => match converge(ctx, id, back.enabled).await {
            Ok(()) => "undone".to_owned(),
            Err(g) => format!("undone, marker {} failed: {}", g.step, g.error.detail),
        },
        Ok(false) => match converge(ctx, id, false).await {
            Ok(()) => "kept: D1 changed since this write".to_owned(),
            Err(g) => format!("kept, marker {} failed: {}", g.step, g.error.detail),
        },
        // D1 is out of reach, and another request may have switched it off meanwhile: one
        // more delete, so a failed cleanup cannot leave the marker on against its 204.
        Err(e) => {
            let again = outcome(marker(ctx, id, false).await);
            format!("failed: {}; marker delete {again}", e.detail)
        }
    };
    report(ctx, p, id, Toggle::Enable, &f, &cleanup, &undo).await;
    f.error
}

/// A disable whose D1 write landed but whose marker did not converge. Never undone: off is
/// the safe side, and an undo could turn on a plugin another request has just switched off.
/// The marker delete is tried once more; if that works, the disable stands: 204, a warning
/// line, and no error entry (the caller writes the usual "changed" one). If not, D1 is read
/// again: still off (or unreadable), the answer is 503 `plugin.cleanup_pending`, off in
/// settings with the marker still to remove, so the plugin may act until the next toggle or
/// `blog deploy`; on (another request enabled it meanwhile), the step's own error.
pub(super) async fn failed_disable(ctx: &Ctx, p: &Principal, id: &str, f: Failed) -> Result<()> {
    let retried = match cleanup(ctx, id, "disable:cleanup").await {
        Ok(()) => {
            worker::console_warn!(
                "plugin.toggle_retried id={id} on=false step={} error={} cleanup=done",
                f.step,
                f.error.detail
            );
            return Ok(());
        }
        Err(e) => format!("failed: {}", e.detail),
    };
    let seen = ctx
        .store
        .list_plugins()
        .await
        .ok()
        .map(|all| all.iter().any(|s| s.id == id && s.enabled));
    let undo = "never (off is the safe side)";
    report(ctx, p, id, Toggle::Disable(seen), &f, &retried, undo).await;
    if seen == Some(true) {
        return Err(f.error);
    }
    Err(Error::new(
        ErrorCode::PluginCleanupPending,
        format!("plugin {id}: off in settings; its R2 marker is still to be removed"),
    ))
}

/// A disable whose jobs Worker rebuild failed: switched on again, only while D1 still holds
/// this request's own write. Returns the error to answer.
async fn undo_disable(ctx: &Ctx, p: &Principal, id: &str, written: i64, error: Error) -> Error {
    let ours = ctx.store.list_plugins().await.map(|all| {
        all.iter()
            .any(|s| s.id == id && !s.enabled && s.updated_at == written)
    });
    let undo = match ours {
        Ok(true) => {
            let back = PluginState {
                id: id.to_owned(),
                enabled: true,
                disabled_reason: None,
                updated_at: ctx.now,
            };
            match ctx.store.toggle_plugin(&back).await {
                Ok(_) => match converge(ctx, id, true).await {
                    Ok(()) => "undone".to_owned(),
                    Err(g) => format!("undone, marker {} failed: {}", g.step, g.error.detail),
                },
                Err(e) => format!("failed: {}", e.detail),
            }
        }
        Ok(false) => "kept: D1 changed since this write".to_owned(),
        Err(e) => format!("failed: {}", e.detail),
    };
    let f = Failed {
        step: "deploy",
        error,
    };
    report(ctx, p, id, Toggle::Disable(Some(true)), &f, "none", &undo).await;
    f.error
}

/// One more marker delete after a failure (the safe direction); `point` is a test hook.
pub(super) async fn cleanup(ctx: &Ctx, id: &str, point: &str) -> Result<()> {
    fail_at(ctx, point).await?;
    marker(ctx, id, false).await
}

pub(super) fn outcome(r: Result<()>) -> String {
    r.map_or_else(|e| format!("failed: {}", e.detail), |()| "done".to_owned())
}

/// Which toggle failed; a disable carries its re-read of D1 (`None`: that failed too).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Toggle {
    Enable,
    Disable(Option<bool>),
}

/// The one Worker log line and the one system log entry (seen in the admin's log, with the
/// error code's plain message) for a toggle that failed after its D1 write.
pub(super) async fn report(
    ctx: &Ctx,
    p: &Principal,
    id: &str,
    toggle: Toggle,
    f: &Failed,
    cleanup: &str,
    undo: &str,
) {
    let on = toggle == Toggle::Enable;
    let d1 = match toggle {
        Toggle::Enable => "",
        Toggle::Disable(None) => " d1=unread",
        Toggle::Disable(Some(true)) => " d1=on",
        Toggle::Disable(Some(false)) => " d1=off",
    };
    worker::console_error!(
        "plugin.toggle_failed id={id} on={on} step={} error={} cleanup={cleanup} undo={undo}{d1}",
        f.step,
        f.error.detail
    );
    // Pending only while the plugin is still off (or D1 cannot say): an enable that came in
    // between owns the marker now.
    let code = if matches!(toggle, Toggle::Disable(None | Some(false))) {
        ErrorCode::PluginCleanupPending
    } else {
        f.error.code
    };
    ctx.syslog(
        p.event(ctx, EventKind::PluginChanged)
            .subject(id)
            .field(
                "action",
                if on {
                    "plugin.enable"
                } else {
                    "plugin.disable"
                },
            )
            .field("step", f.step)
            .field("cleanup", cleanup)
            .field("undo", undo)
            .error(code),
    )
    .await;
}

/// After this request's D1 write: writes the marker as `on`, re-reads D1, and while the two
/// differ writes the marker again from what it read. Why any overlap of toggles converges:
/// the last marker write overall, by some request R, is followed by R's own read, and R stops
/// only when that read equals what it wrote. The last D1 write comes before that marker
/// write, since its own request writes the marker after it, so R's read sees D1's final
/// state and the marker matches it. Reading D1 only before the write would not do: two
/// requests may both read, then write in the reverse order. Logs nothing: the caller does.
pub(super) async fn converge(ctx: &Ctx, id: &str, mut on: bool) -> std::result::Result<(), Failed> {
    let failed = |step, error| Failed { step, error };
    for round in 0..4 {
        let point = if on {
            "enable:marker"
        } else {
            "disable:marker"
        };
        fail_at(ctx, point).await.map_err(|e| failed("marker", e))?;
        marker(ctx, id, on).await.map_err(|e| failed("marker", e))?;
        if round == 0 && on {
            pause(ctx, "enable:before_check").await;
        }
        let point = if on { "enable:check" } else { "disable:check" };
        fail_at(ctx, point).await.map_err(|e| failed("check", e))?;
        let now = ctx
            .store
            .list_plugins()
            .await
            .map_err(|e| failed("check", e))?
            .iter()
            .any(|p| p.id == id && p.enabled);
        if now == on {
            return Ok(());
        }
        on = now;
    }
    // Only a storm of toggles gets here; the next toggle or `blog deploy` sets it right.
    Err(failed(
        "unsettled",
        Error::new(
            ErrorCode::PluginMarkerFailed,
            format!(
                "plugin {id}: its state kept changing while its R2 marker was written; try again"
            ),
        ),
    ))
}

/// Puts (`on`) or deletes the plugin's marker `plugins/on/<id>` in the MEDIA bucket.
pub(super) async fn marker(ctx: &Ctx, id: &str, on: bool) -> Result<()> {
    let key = format!("{}{id}", plumblog_model::PLUGIN_ON_PREFIX);
    let done = match ctx.env.bucket(&marker_bucket(&ctx.env)) {
        Ok(b) if on => b.put(&key, Vec::<u8>::new()).execute().await.map(|_| ()),
        Ok(b) => b.delete(&key).await,
        Err(e) => Err(e),
    };
    done.map_err(|e| {
        Error::new(
            ErrorCode::PluginMarkerFailed,
            format!("plugin {id}: its R2 marker {key} (on={on}) was not changed: {e}"),
        )
    })
}

/// A failure injected at `point` (test builds only, [`crate::test_hooks::fail_at`]), as the
/// marker error the toggle reports.
pub(super) async fn fail_at(ctx: &Ctx, point: &str) -> Result<()> {
    crate::test_hooks::fail_at(ctx, point, ErrorCode::PluginMarkerFailed).await
}

/// The marker's bucket; a test build may name a missing binding to make every marker write
/// fail (same locks as the other test hooks: the cargo feature and `PLUMBLOG_CONTRACT_TESTS`).
pub(super) fn marker_bucket(env: &worker::Env) -> String {
    #[cfg(feature = "contract-tests")]
    if env
        .var("PLUMBLOG_CONTRACT_TESTS")
        .is_ok_and(|v| v.to_string() == "wipe-db")
        && let Ok(v) = env.var("PLUMBLOG_TEST_MARKER_BUCKET")
    {
        return v.to_string();
    }
    let _ = env;
    "MEDIA".to_owned()
}
