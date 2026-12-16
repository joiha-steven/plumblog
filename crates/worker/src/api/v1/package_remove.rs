//! `DELETE /api/v1/packages/plugins/{author}/{name}`: removing a switched-off plugin in one call
//! (decision 2026-12-13-plugin-off-keeps-data). The older versions go first, each as the
//! per-version route deletes it; then the last one, after `uninstall` and forgetting its data
//! (`plugin_events::before_version`). Each step is the per-version delete, so a retry after a
//! partial run picks up what is left. A part that is off is not in the plugin Worker, so before
//! `uninstall` the Worker is redeployed carrying it, and after, redeployed without it (decision
//! 2026-12-15-plugin-remove-runs-uninstall); neither deploy failing stops the removal.

use plumblog_model::package_store::PackageRef;
use plumblog_model::{Error, ErrorCode, Permission, Result};
use plumblog_syslog::EventKind;
use worker::js_sys::Object;

use super::packages::{module, set};
use super::{Input, plugin_parts};
use crate::api::{Ctx, Principal, Reply};
use crate::lazy_js;

/// # Errors
/// `package.in_use` while the plugin is switched on, `store.not_found` with nothing stored,
/// `plugin.removal_interrupted` when it was switched on again after its data was forgotten, or
/// the module's refusal.
pub async fn remove_plugin(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManagePlugins)?;
    let (author, name) = (
        input.str("author").unwrap_or_default(),
        input.str("name").unwrap_or_default(),
    );
    let id = format!("{author}/{name}");
    // Two removals at once would both send `uninstall`: the second is turned away. Claimed
    // before the versions are read, so a removal that ended just before is not run again on
    // what it already deleted.
    let holder = ctx.request_id.as_str();
    let Some(claim) = crate::plugin_events::claim_removal(&ctx.store, &id, holder, ctx.now).await?
    else {
        return Err(Error::new(
            ErrorCode::UpdateRunBusy,
            format!("plugin {id} is being removed by another request; try again in a minute"),
        ));
    };
    let out = claimed(ctx, p, (author, name), input.str("token")).await;
    if let Err(e) = crate::plugin_events::release_removal(&ctx.store, &claim).await {
        // The claim then ends by itself (`claim_removal`).
        worker::console_warn!("plugin.remove_release_failed id={id} error={}", e.detail);
    }
    out
}

/// The removal once claimed: the versions as they are now, then [`versions_away`].
async fn claimed(
    ctx: &Ctx,
    p: &Principal,
    (author, name): (&str, &str),
    token: Option<&str>,
) -> Result<Reply> {
    let id = format!("{author}/{name}");
    let (versions, on) = crate::plugin_events::plugin_versions(&ctx.store, &id).await?;
    if on {
        return Err(Error::new(
            ErrorCode::PackageInUse,
            format!("plugin {id} is switched on; switch it off first"),
        ));
    }
    let Some((last, older)) = versions.split_last() else {
        return Err(Error::new(
            ErrorCode::NotFound,
            format!("plugin {id} is not installed"),
        ));
    };
    versions_away(ctx, p, (author, name), (last, older), token).await
}

/// Deletes `older`, then `last` after its `uninstall`, with the carried code around it.
async fn versions_away(
    ctx: &Ctx,
    p: &Principal,
    (author, name): (&str, &str),
    (last, older): (&String, &[String]),
    token: Option<&str>,
) -> Result<Reply> {
    let id = format!("{author}/{name}");
    for v in older {
        one(ctx, p, author, name, v, false).await?;
    }
    let carried = carry(ctx, p, &id, last, token).await?;
    let out = async {
        let forgot = crate::plugin_events::before_version(ctx, p, &id, last, true).await?;
        // A test holds one removal here, past `uninstall`, while another runs.
        crate::test_hooks::pause(ctx, "plugin:remove:sent").await;
        interrupted(
            one(ctx, p, author, name, last, true).await,
            forgot,
            &id,
            last,
        )
    }
    .await;
    // Whatever happened since, the carried code must not stay uploaded for a part that is off.
    if carried {
        redeploy(ctx, p, &id, (token, None), "drop").await;
    }
    out
}

/// Redeploys the plugin Worker with `id@last`'s part though it is off, when it has one and the
/// blog has a `JOBS` binding, then waits until `JOBS` answers with that code (`plugin_events::live`;
/// not live in time is a `plugin.unavailable` line at step `live`, and `uninstall` still goes). `true` when a deploy
/// was tried that may have reached Cloudflare (a refusal before any call, no token or the admin
/// switch, uploads nothing).
async fn carry(
    ctx: &Ctx,
    p: &Principal,
    id: &str,
    last: &str,
    token: Option<&str>,
) -> Result<bool> {
    let Some(r) = crate::plugin_events::carried(ctx, id, last).await? else {
        return Ok(false);
    };
    let deployed = redeploy(ctx, p, id, (token, Some(&r)), "carry").await;
    let name = id.split_once('/').map_or(id, |(_, n)| n);
    if deployed == Deployed::Up && !crate::plugin_events::live(ctx, name).await {
        worker::console_warn!("plugin.remove_not_live id={id}");
        ctx.syslog(
            p.event(ctx, EventKind::PluginUnavailable)
                .subject(id)
                .field("action", "plugin.remove")
                .field("step", "live"),
        )
        .await;
    }
    Ok(deployed != Deployed::Refused)
}

/// How one deploy of the removal went.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Deployed {
    Up,
    /// Failed, perhaps after reaching Cloudflare.
    Failed,
    /// Refused before any Cloudflare call: no token, or the admin switch off.
    Refused,
}

/// One deploy of the removal, by `plugin_parts::deploy`'s rules: with `token` (the `POST` form
/// the `blog` CLI sends) or else the remembered one, which a session may use behind the admin
/// switch and an API token may not (`update.token_missing`: the `DELETE` has no body, and a
/// token never goes in a URL). A failure is logged at
/// `step` and does not stop the removal: without the code, the runtime still drops the part's
/// tables; with it left, the part gets no event and the next deploy drops it.
async fn redeploy(
    ctx: &Ctx,
    p: &Principal,
    id: &str,
    (token, carry): (Option<&str>, Option<&PackageRef>),
    step: &str,
) -> Deployed {
    let Err(e) = plugin_parts::deploy(ctx, p, id, token, carry).await else {
        return Deployed::Up;
    };
    worker::console_warn!(
        "plugin.remove_deploy_failed id={id} step={step} error={}",
        e.detail
    );
    ctx.syslog(
        p.event(ctx, EventKind::PluginChanged)
            .subject(id)
            .field("action", "plugin.remove")
            .field("step", step)
            .error(e.code),
    )
    .await;
    if matches!(
        e.code,
        ErrorCode::UpdateTokenMissing | ErrorCode::UpdateAdminDisabled
    ) {
        Deployed::Refused
    } else {
        Deployed::Failed
    }
}

/// A last version's delete refused with `package.in_use` after its data was forgotten: switched
/// on in another tab between `uninstall` and the delete. `package.in_use` alone would read as
/// "nothing happened", so it is `plugin.removal_interrupted`.
pub(super) fn interrupted(
    r: Result<Reply>,
    forgot: bool,
    id: &str,
    version: &str,
) -> Result<Reply> {
    match r {
        Err(e) if forgot && e.code == ErrorCode::PackageInUse => Err(Error::new(
            ErrorCode::PluginRemovalInterrupted,
            format!(
                "plugin {id}'s data was removed, but it was switched on again before version \
                 {version} was deleted; switch it off and remove it again"
            ),
        )),
        other => other,
    }
}

/// The per-version delete of the packages module, its logs written, its refusal as the error.
/// `whole`: the last version of the one-call removal, the only delete that may take the active
/// version (the per-version route never does).
async fn one(
    ctx: &Ctx,
    p: &Principal,
    author: &str,
    name: &str,
    version: &str,
    whole: bool,
) -> Result<Reply> {
    let params = Object::new();
    for (k, v) in [
        ("kind", "plugin"),
        ("author", author),
        ("name", name),
        ("version", version),
    ] {
        set(&params, k, &v.into());
    }
    set(&params, "whole", &whole.into());
    let handed = Object::new();
    set(&handed, "route", &"remove".into());
    set(&handed, "params", &params);
    set(&handed, "json", &Object::new());
    let out = module(ctx, &handed, None).await?;
    lazy_js::answer(ctx, p, &out, 200, &[]).await
}
