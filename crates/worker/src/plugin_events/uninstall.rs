//! `POST /api/v1/plugins/<name>/uninstall`: the owner's (or `blog deploy`'s) call that sends
//! `uninstall` to the plugin Worker, then forgets the part's results and install state, worked
//! or failed (the failure is logged), as the contract says.

use plumblog_model::plugin_server::EventBody;
use plumblog_model::{Error, ErrorCode, Permission, Result};
use plumblog_syslog::Scope;

use super::send::{self, Answer, Sender};
use super::{log, parts, rpc, store};
use crate::api::v1::Input;
use crate::api::{Ctx, Principal, Reply};
use crate::webhooks::SUBREQUESTS;

/// Sends `uninstall` to the part named in the path. 204 once it is forgotten; 404 for a plugin
/// with no server part; 409 without a `JOBS` binding or when the plugin Worker did not answer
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
        scope: &scope,
        jobs,
        urls,
        site,
        left: std::cell::Cell::new(SUBREQUESTS - 8),
    };
    let (answer, _) = sender.answer(&part, EventBody::Uninstall, ctx.now).await;
    if answer == Answer::None {
        return Err(Error::new(
            ErrorCode::Conflict,
            "the plugin Worker did not answer; try again",
        ));
    }
    store::forget(&ctx.store, name).await?;
    if answer == Answer::Worked {
        log::changed(&ctx.store, &scope, name, "uninstalled", &part.version).await;
    }
    Ok(Reply::empty())
}
