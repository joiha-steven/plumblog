//! The mail settings (docs/architecture/mail.md): the owner's comment digest (switch and two
//! addresses) and readers' reply subscriptions (`mail_replies`). The checks before they are
//! stored and what follows a write. Session-only keys (a token cannot move or start the mail),
//! so these run for the signed-in owner only.

use plumblog_model::{Error, ErrorCode, Result, api};
use plumblog_store::{CommentStore, SettingsStore};

use crate::api::Ctx;
use crate::api::body::json_string;

use super::invalid;

const KEYS: [&str; 4] = [
    api::MAIL_COMMENTS_SETTING,
    api::MAIL_TO_SETTING,
    api::MAIL_FROM_SETTING,
    api::MAIL_REPLIES_SETTING,
];

/// Refuses a value the job could not use: a switch that is not a JSON bool (anything else
/// would read as off), an address that is not one plain address, and the switch while
/// anonymity mode is on (the names and the owner's address would go to a mail service).
///
/// # Errors
/// `input.invalid` on the value, or `settings.anonymity_on`; for `mail_replies` see [`check_replies`].
pub(super) async fn check(ctx: &Ctx, key: &str, value: &str) -> Result<()> {
    if key == api::MAIL_REPLIES_SETTING {
        return check_replies(ctx, value).await;
    }
    if key == api::MAIL_COMMENTS_SETTING {
        if value != "true" && value != "false" {
            return Err(invalid("value", "true or false"));
        }
        let anonymous = ctx
            .store
            .get_setting(api::ANONYMITY_SETTING)
            .await?
            .as_deref()
            == Some("true");
        if value == "true" && anonymous {
            return Err(Error::new(
                ErrorCode::AnonymityOn,
                "mail_comments: anonymity mode is on, so no email is sent; turn the mode off first",
            )
            .at("value"));
        }
    }
    if (key == api::MAIL_TO_SETTING || key == api::MAIL_FROM_SETTING)
        && !json_string(value).is_some_and(|a| plumblog_mail::valid_address(&a))
    {
        return Err(invalid("value", "one plain email address"));
    }
    Ok(())
}

/// Readers' reply subscriptions go on only when they can work: not in anonymity mode (no reader
/// address may be kept), on the Workers Paid plan, and with a sender address stored. Off is
/// always allowed.
///
/// # Errors
/// `input.invalid` (not a bool, or no valid `mail_from`), `settings.anonymity_on` or
/// `settings.paid_plan_required`.
async fn check_replies(ctx: &Ctx, value: &str) -> Result<()> {
    if value != "true" && value != "false" {
        return Err(invalid("value", "true or false"));
    }
    if value == "false" {
        return Ok(());
    }
    let g = ctx.store.replies_gate().await?;
    if g.anonymity {
        return Err(Error::new(
            ErrorCode::AnonymityOn,
            "mail_replies: anonymity mode is on, so no reader address is kept; turn the mode off first",
        )
        .at("value"));
    }
    if !g.paid {
        return Err(Error::new(
            ErrorCode::PaidPlanRequired,
            "mail_replies: mail to readers needs the Workers Paid plan (setting cloudflare_plan)",
        )
        .at("value"));
    }
    if !g.from.as_deref().is_some_and(plumblog_mail::valid_address) {
        return Err(invalid(
            "value",
            "a sender address (mail_from) stored first",
        ));
    }
    Ok(())
}

/// After a write: switching the digest on starts it from the comments waiting now, so a backlog
/// is never mailed.
///
/// # Errors
/// The store's error (the switch is then put back off).
pub(super) async fn after(ctx: &Ctx, key: &str, value: &str) -> Result<()> {
    if key == api::MAIL_REPLIES_SETTING && value != "true" {
        return dropped(ctx, key).await;
    }
    if key == api::MAIL_COMMENTS_SETTING && value == "true" {
        let started = async {
            let newest = ctx.store.newest_pending().await?;
            ctx.store.mail_start(newest.0).await
        }
        .await;
        if let Err(e) = started {
            // The switch is already stored; undo it so the switch and the status never disagree.
            worker::console_error!(
                "[{}] mail digest start failed, switch put back off: {e}",
                ctx.request_id.as_str()
            );
            if let Err(undo) = ctx.store.delete_setting(api::MAIL_COMMENTS_SETTING).await {
                worker::console_error!(
                    "[{}] mail digest: putting the switch back off failed too: {undo}",
                    ctx.request_id.as_str()
                );
            }
            return Err(e);
        }
    }
    Ok(())
}

/// After a delete: removing `mail_replies` is switching it off.
///
/// # Errors
/// The store's error.
pub(super) async fn dropped(ctx: &Ctx, key: &str) -> Result<()> {
    if key == api::MAIL_REPLIES_SETTING {
        // Unconfirmed rows go with the switch, so no confirmation is sent once it is off.
        ctx.store.subs_drop_pending().await?;
    }
    Ok(())
}

/// Turning anonymity mode on switches both mails off, forgets both addresses and deletes every
/// reader subscription (each holds an address).
///
/// # Errors
/// The store's error.
pub(super) async fn forget(ctx: &Ctx) -> Result<()> {
    for k in KEYS {
        ctx.store.delete_setting(k).await?;
    }
    ctx.store.subs_drop_all().await
}
