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
            send_and_forget(ctx, &scope, jobs, &part, Leaving::Gone).await?;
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
/// plugin's last version and the plugin has a server part, sends `uninstall` and forgets its
/// data. A blog with no `JOBS` binding only forgets. Refused (and nothing deleted) when the
/// plugin Worker does not answer. `true` when the part's data was forgotten.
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
/// delete the active last version of a switched-off plugin, and which forgets the data even
/// when the plugin Worker does not answer (decision 2026-12-15-plugin-remove-runs-uninstall: the
/// next deploy drops the part's tables).
///
/// # Errors
/// As [`before_remove`]; never `plugin.uninstall_unanswered` with `whole`.
pub async fn before_version(
    ctx: &Ctx,
    p: &Principal,
    id: &str,
    version: &str,
    whole: bool,
) -> Result<bool> {
    let Some((_, part)) = leaving(ctx, id, version, whole).await? else {
        return Ok(false);
    };
    let scope = Scope::new(ctx.request_id.clone(), Some(p.user()?.id));
    match rpc::binding(&ctx.env) {
        Some(jobs) => send_and_forget(ctx, &scope, jobs, &part, Leaving::Removed { whole }).await?,
        None => store::forget(&ctx.store, &part.name).await?,
    }
    Ok(true)
}

/// The package `id@version` and its server part when deleting it takes the plugin away (as
/// [`before_version`] sees it, `whole` the one-call removal) and the blog has a `JOBS` binding:
/// what `remove_plugin` uploads once more, though off, so the part's `uninstall` hook runs.
///
/// # Errors
/// A store error.
pub async fn carried(ctx: &Ctx, id: &str, version: &str) -> Result<Option<PackageRef>> {
    if rpc::binding(&ctx.env).is_none() {
        return Ok(None);
    }
    Ok(leaving(ctx, id, version, true).await?.map(|(r, _)| r))
}

/// How many `info()` calls [`live`] makes, [`LIVE_STEP_MS`] apart. Cloudflare routes `JOBS` to
/// a new upload only after a few seconds (about 4 on the 2026-12-15 drill): until then an
/// `uninstall` reaches the old code, which does not carry the part, and its hook never runs.
const LIVE_TRIES: u32 = 10;
const LIVE_STEP_MS: u64 = 1_000;

/// Whether the plugin Worker answering `JOBS` carries the part `name`, asked until it does.
pub async fn live(ctx: &Ctx, name: &str) -> bool {
    let Some(jobs) = rpc::binding(&ctx.env) else {
        return false;
    };
    for n in 0..LIVE_TRIES {
        if n > 0 {
            worker::Delay::from(std::time::Duration::from_millis(LIVE_STEP_MS)).await;
        }
        let info = rpc::info(&jobs).await;
        if info.is_ok_and(|i| i.plugins.iter().any(|p| p.name == name)) {
            return true;
        }
    }
    false
}

/// [`carried`] without the binding check: `None` unless the last version goes and has a part.
async fn leaving(
    ctx: &Ctx,
    id: &str,
    version: &str,
    whole: bool,
) -> Result<Option<(PackageRef, super::plan::Part)>> {
    let Some(hash) = store::last_version(&ctx.store, id, version, whole).await? else {
        return Ok(None);
    };
    let Some(r) = PackageRef::new(PackageKind::Plugin, id, version, &hash) else {
        return Ok(None);
    };
    // `None` too for a plugin without a server part: nothing to send.
    Ok(parts::of_package(&ctx.env, &r.value())
        .await
        .map(|part| (r, part)))
}

/// Whose data [`send_and_forget`] forgets.
#[derive(Clone, Copy)]
enum Leaving {
    /// A plugin gone from the blog: its data is kept if a package by its name came back
    /// meanwhile, and nothing is forgotten without an answer.
    Gone,
    /// A package being deleted; `whole`, the one-call removal, forgets without an answer too.
    Removed { whole: bool },
}

/// Sends `uninstall` to `part`; on an answer (with [`Leaving::Removed`] `whole`, on none too)
/// forgets its results and install state.
async fn send_and_forget(
    ctx: &Ctx,
    scope: &Scope,
    jobs: worker::wasm_bindgen::JsValue,
    part: &super::plan::Part,
    leaving: Leaving,
) -> Result<()> {
    let gone = matches!(leaving, Leaving::Gone);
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
        if !matches!(leaving, Leaving::Removed { whole: true }) {
            return Err(unanswered());
        }
        // `Sender::answer` logged `plugin.unavailable`; the next deploy's reconcile sends
        // `uninstall` again to the part's install state, which drops its tables.
        forget().await?;
        log::changed(&ctx.store, scope, &part.name, "forgotten", &part.version).await;
        return Ok(());
    }
    forget().await?;
    if answer == Answer::Worked {
        log::changed(&ctx.store, scope, &part.name, "uninstalled", &part.version).await;
    }
    Ok(())
}
