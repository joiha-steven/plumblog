//! Sending `uninstall` to the plugin Worker, then forgetting the part's results and install
//! state, worked or failed (the failure is logged), as the contract says. Two callers: deleting a
//! plugin's last installed version ([`before_remove`], decision 2026-12-13-plugin-off-keeps-data:
//! switching a plugin off keeps its data), and `POST /api/v1/plugins/<name>/uninstall`, the
//! clean-up for a plugin that is gone from the blog but left data behind.

use plumblog_model::package_store::{PackageKind, PackageRef};
use plumblog_model::plugin_server::EventBody;
use plumblog_model::{Error, ErrorCode, Permission, Result};
use plumblog_syslog::Scope;

use super::send::{self, Answer, Sender};
use super::{log, parts, rpc, store};
use crate::api::v1::Input;
use crate::api::{Ctx, Principal, Reply};
use crate::webhooks::SUBREQUESTS;

/// `POST /api/v1/plugins/<name>/uninstall`: the clean-up for a plugin this blog no longer has (no
/// bundled plugin and no package by that name) that left data or an install behind. Sends
/// `uninstall` when the plugin Worker still carries it, then forgets its results and install
/// state; with the Worker unbound or no longer carrying it, only forgets. 204 once forgotten.
/// 409 `store.conflict` for a plugin still here, bundled or installed (switching off keeps its data;
/// removing a package is `DELETE /api/v1/packages/plugins/{author}/{name}`). 404 with nothing
/// left. 503 `plugin.uninstall_unanswered` when the plugin Worker did not answer (nothing
/// forgotten then, so a retry sends it again).
pub async fn uninstall(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManagePlugins)?;
    let name = input.str("name").unwrap_or_default();
    if parts::is_bundled(name) {
        return Err(Error::new(
            ErrorCode::Conflict,
            "a bundled plugin stays with the build; switch it off instead (its data is kept)",
        )
        .at("name"));
    }
    let (package, state) = store::leftover(&ctx.store, name).await?;
    if package {
        return Err(installed());
    }
    let scope = Scope::new(ctx.request_id.clone(), Some(p.user()?.id));
    let carried = match rpc::binding(&ctx.env) {
        Some(jobs) => match rpc::info(&jobs).await {
            Ok(info) => parts::carried(&info, name).map(|part| (jobs, part)),
            Err(why) => {
                send::info_failed(&ctx.store, &scope, why).await;
                return Err(unanswered());
            }
        },
        None => None,
    };
    match carried {
        Some((jobs, part)) => {
            // Installed again (another tab) while `info` was read: leave it alone.
            if store::leftover(&ctx.store, name).await?.0 {
                return Err(installed());
            }
            send_and_forget(ctx, &scope, jobs, &part, true).await?;
        }
        None if state => {
            store::forget_gone(&ctx.store, name).await?;
            log::changed(&ctx.store, &scope, name, "forgotten", "").await;
        }
        None => {
            return Err(Error::new(
                ErrorCode::NotFound,
                "no plugin by that name has data or an install left",
            )
            .at("name"));
        }
    }
    Ok(Reply::empty())
}

fn installed() -> Error {
    Error::new(
        ErrorCode::Conflict,
        "this plugin is installed; remove it with DELETE /api/v1/packages/plugins/{author}/{name}",
    )
    .at("name")
}

fn unanswered() -> Error {
    Error::new(
        ErrorCode::PluginUninstallUnanswered,
        "the plugin Worker did not answer uninstall; try again",
    )
}

/// Before `DELETE /api/v1/packages/plugins/{author}/{name}/{version}`: when that takes away the
/// plugin's last version and the plugin has a server part, sends `uninstall` while the plugin
/// Worker still carries its code, and forgets its data. A blog with no `JOBS` binding only
/// forgets. Refused (and nothing deleted) when the plugin Worker does not answer. `true` when the
/// part's data was forgotten.
///
/// # Errors
/// `plugin.uninstall_unanswered` when the plugin Worker did not answer, or a store error.
pub async fn before_remove(ctx: &Ctx, p: &Principal, input: &Input) -> Result<bool> {
    let id = format!(
        "{}/{}",
        input.str("author").unwrap_or_default(),
        input.str("name").unwrap_or_default()
    );
    before_version(ctx, p, &id, input.str("version").unwrap_or_default(), false).await
}

/// [`before_remove`] for plugin package `id@version`; `whole` for the one-call removal, which may
/// delete the active last version of a switched-off plugin.
///
/// # Errors
/// As [`before_remove`].
pub async fn before_version(
    ctx: &Ctx,
    p: &Principal,
    id: &str,
    version: &str,
    whole: bool,
) -> Result<bool> {
    let Some(hash) = store::last_version(&ctx.store, id, version, whole).await? else {
        return Ok(false);
    };
    let Some(r) = PackageRef::new(PackageKind::Plugin, id, version, &hash) else {
        return Ok(false);
    };
    // `None` too for a plugin without a server part: nothing to send.
    let Some(part) = parts::of_package(&ctx.env, &r.value()).await else {
        return Ok(false);
    };
    let scope = Scope::new(ctx.request_id.clone(), Some(p.user()?.id));
    match rpc::binding(&ctx.env) {
        Some(jobs) => send_and_forget(ctx, &scope, jobs, &part, false).await?,
        None => store::forget(&ctx.store, &part.name).await?,
    }
    Ok(true)
}

/// Sends `uninstall` to `part`; on any answer forgets its results and install state (`gone`: a
/// plugin gone from the blog, whose data is kept if a package by its name came back meanwhile).
async fn send_and_forget(
    ctx: &Ctx,
    scope: &Scope,
    jobs: worker::wasm_bindgen::JsValue,
    part: &super::plan::Part,
    gone: bool,
) -> Result<()> {
    let forget = async || {
        if gone {
            store::forget_gone(&ctx.store, &part.name).await
        } else {
            store::forget(&ctx.store, &part.name).await
        }
    };
    // A part sharing no contract number with this core cannot be spoken to (a package with
    // one is refused at install, so this is a defence): its data still goes.
    if part.speaks().is_none() {
        forget().await?;
        log::changed(&ctx.store, scope, &part.name, "forgotten", &part.version).await;
        return Ok(());
    }
    let urls = crate::pages::post_urls(&ctx.store).await;
    let Some(site) = send::site(&urls) else {
        return Err(Error::new(
            ErrorCode::Conflict,
            "the site settings could not be read",
        ));
    };
    let sender = Sender {
        env: &ctx.env,
        store: &ctx.store,
        scope,
        jobs,
        urls,
        site,
        left: std::cell::Cell::new(SUBREQUESTS - 8),
    };
    let (answer, _) = sender.answer(part, EventBody::Uninstall, ctx.now).await;
    if answer == Answer::None {
        return Err(unanswered());
    }
    forget().await?;
    if answer == Answer::Worked {
        log::changed(&ctx.store, scope, &part.name, "uninstalled", &part.version).await;
    }
    Ok(())
}
