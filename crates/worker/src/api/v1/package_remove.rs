//! `DELETE /api/v1/packages/plugins/{author}/{name}`: removing a switched-off plugin in one call
//! (decision 2026-12-13-plugin-off-keeps-data). The older versions go first, each as the
//! per-version route deletes it; then the last one, after `uninstall` and forgetting its data
//! (`plugin_events::before_version`). Each step is the per-version delete, so a retry after a
//! partial run picks up what is left.

use plumblog_model::{Error, ErrorCode, Permission, Result};
use worker::js_sys::Object;

use super::Input;
use super::packages::{module, set};
use crate::api::{Ctx, Principal, Reply};
use crate::lazy_js;

/// # Errors
/// `package.in_use` while the plugin is switched on, `store.not_found` with nothing stored,
/// `plugin.uninstall_unanswered` (503) when the plugin Worker did not answer `uninstall` (the older versions are gone
/// then, the last one is kept), `plugin.removal_interrupted` when it was switched on again after
/// its data was forgotten, or the module's refusal.
pub async fn remove_plugin(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManagePlugins)?;
    let (author, name) = (
        input.str("author").unwrap_or_default(),
        input.str("name").unwrap_or_default(),
    );
    let id = format!("{author}/{name}");
    let (versions, on) = crate::plugin_events::plugin_versions(&ctx.store, &id).await?;
    if versions.is_empty() {
        return Err(Error::new(
            ErrorCode::NotFound,
            format!("plugin {id} is not installed"),
        ));
    }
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
    for v in older {
        one(ctx, p, author, name, v, false).await?;
    }
    let forgot = crate::plugin_events::before_version(ctx, p, &id, last, true).await?;
    interrupted(
        one(ctx, p, author, name, last, true).await,
        forgot,
        &id,
        last,
    )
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
