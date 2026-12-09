//! `GET /api/v1/media/uncleaned`: how many images `blog media clean` has not cleaned yet
//! (docs/ARCHITECTURE.md, Anonymity mode). The admin shows the count; the CLI does the work.

use plumblog_model::api::ANONYMITY_SETTING;
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{SettingsStore, anonymity};

use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};

/// 409 `media.anonymity_off` unless the mode is on (one settings read), else `{"left": n}`.
pub async fn count(ctx: &Ctx) -> Result<Reply> {
    let on = ctx.store.get_setting(ANONYMITY_SETTING).await?;
    if !anonymity::is_on(on.as_deref()) {
        return Err(Error::new(
            ErrorCode::MediaAnonymityOff,
            "cleaning existing media works only while anonymity mode is on",
        ));
    }
    let left = ctx.store.media_uncleaned().await?;
    Ok(Reply::json(200, object(&[("left", Out::Int(left))])))
}
