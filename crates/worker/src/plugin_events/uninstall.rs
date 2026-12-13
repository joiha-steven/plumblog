//! Sending `uninstall` to the plugin Worker, then forgetting the part's results and install
//! state, worked or failed (the failure is logged), as the contract says. Two callers: deleting a
//! plugin's last installed version ([`before_remove`], decision 2026-12-13-plugin-off-keeps-data:
//! switching a plugin off keeps its data), and `POST /api/v1/plugins/<name>/uninstall`, the
//! plain send for `blog deploy` and the CLI.

use plumblog_model::package_store::{PackageKind, PackageRef};
use plumblog_model::plugin_server::EventBody;
use plumblog_model::{Error, ErrorCode, Permission, Result};
use plumblog_syslog::Scope;

use super::send::{self, Answer, Sender};
use super::{log, parts, rpc, store};
use crate::api::v1::Input;
use crate::api::{Ctx, Principal, Reply};
use crate::webhooks::SUBREQUESTS;

/// Sends `uninstall` to the part named in the path. 204 once it is forgotten; 404 for a plugin
/// with no server part; 409 without a `JOBS` binding; 503 `plugin.uninstall_unanswered` when the plugin Worker did not answer
/// (nothing forgotten then, so a retry sends it again).
pub async fn uninstall(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManagePlugins)?;
    let name = input.str("name").unwrap_or_default();
    let user = p.user()?;
    let scope = Scope::new(ctx.request_id.clone(), Some(user.id));
    let Some(jobs) = rpc::binding(&ctx.env) else {
        return Err(Error::new(
            ErrorCode::Conflict,
            "this blog has no plugin Worker bound as JOBS",
        ));
    };
    let Some(part) = parts::named(&ctx.env, &ctx.store, name).await? else {
        return Err(Error::new(
            ErrorCode::NotFound,
            "no plugin with a server part by that name",
        )
        .at("name"));
    };
    send_and_forget(ctx, &scope, jobs, &part).await?;
    Ok(Reply::empty())
}

/// Before `DELETE /api/v1/packages/plugins/{author}/{name}/{version}`: when that takes away the
/// plugin's last version and the plugin has a server part, sends `uninstall` while the plugin
/// Worker still carries its code, and forgets its data. A blog with no `JOBS` binding only
/// forgets. Refused (and nothing deleted) when the plugin Worker does not answer.
///
/// # Errors
/// `conflict` when the plugin Worker did not answer, or a store error.
pub async fn before_remove(ctx: &Ctx, p: &Principal, input: &Input) -> Result<()> {
    let id = format!(
        "{}/{}",
        input.str("author").unwrap_or_default(),
        input.str("name").unwrap_or_default()
    );
    before_version(ctx, p, &id, input.str("version").unwrap_or_default()).await
}

/// [`before_remove`] for plugin package `id@version`.
///
/// # Errors
/// As [`before_remove`].
pub async fn before_version(ctx: &Ctx, p: &Principal, id: &str, version: &str) -> Result<()> {
    let Some(hash) = store::last_version(&ctx.store, id, version).await? else {
        return Ok(());
    };
    let Some(r) = PackageRef::new(PackageKind::Plugin, id, version, &hash) else {
        return Ok(());
    };
    // `None` too for a plugin without a server part: nothing to send.
    let Some(part) = parts::of_package(&ctx.env, &r.value()).await else {
        return Ok(());
    };
    let scope = Scope::new(ctx.request_id.clone(), Some(p.user()?.id));
    match rpc::binding(&ctx.env) {
        Some(jobs) => send_and_forget(ctx, &scope, jobs, &part).await,
        None => store::forget(&ctx.store, &part.name).await,
    }
}

/// Sends `uninstall` to `part`; on any answer forgets its results and install state.
async fn send_and_forget(
    ctx: &Ctx,
    scope: &Scope,
    jobs: worker::wasm_bindgen::JsValue,
    part: &super::plan::Part,
) -> Result<()> {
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
        return Err(Error::new(
            ErrorCode::PluginUninstallUnanswered,
            "the plugin Worker did not answer uninstall; try again",
        ));
    }
    store::forget(&ctx.store, &part.name).await?;
    if answer == Answer::Worked {
        log::changed(&ctx.store, scope, &part.name, "uninstalled", &part.version).await;
    }
    Ok(())
}
