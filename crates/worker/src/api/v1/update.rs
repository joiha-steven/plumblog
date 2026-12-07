//! The admin updater's routes (owner, session only: the route table says so). The work is in
//! `crate::update`; here only input, answers and the system log.

use plumblog_model::Result;
use plumblog_syslog::EventKind;

use super::Input;
use crate::api::body::{Out, object};
use crate::api::{Ctx, Principal, Reply};
use crate::update::{status, token};

pub async fn get(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let refresh = input.bool("refresh").unwrap_or(false);
    Ok(Reply::json(200, status::status(ctx, refresh).await))
}

pub async fn put_token(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let remember = input.bool("remember").unwrap_or(false);
    match token::put(ctx, input.str("token"), remember).await {
        Ok(on) => {
            let action = if on {
                "update.token_remember"
            } else {
                "update.token_forget"
            };
            ctx.syslog(
                p.event(ctx, EventKind::SettingsChanged)
                    .subject(crate::update::cloudflare::TOKEN_SECRET)
                    .field("action", action),
            )
            .await;
            Ok(Reply::json(
                200,
                object(&[("remember_token", Out::Bool(on))]),
            ))
        }
        Err(r) => Ok(refused(ctx, &r)),
    }
}

/// `{"error": "update.<code>"}`, logged with its (token-free) detail.
pub fn refused(ctx: &Ctx, r: &token::Refused) -> Reply {
    worker::console_error!("[{}] {}: {}", ctx.request_id.as_str(), r.code, r.detail);
    Reply::json(r.status, object(&[("error", Out::Str(r.code.clone()))]))
}
