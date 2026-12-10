//! The daily upload cap and the largest-file settings.

use plumblog_model::api::{
    FILE_UPLOAD_MAX_SETTING, INT_SETTINGS, UPLOAD_DAILY_BYTES_SETTING, UPLOAD_PART_BYTES,
};
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{MediaStore, SettingsStore};

use super::super::Principal;
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};

/// One UTC day, the period of the upload cap.
pub(super) const DAY_MS: i64 = 86_400_000;

/// The daily upload cap: the `upload_daily_bytes` setting, else the plan's default.
pub(super) async fn daily_cap(ctx: &Ctx) -> Result<i64> {
    let default = ctx.plan().await.limits().upload_daily_bytes;
    int_setting(ctx, UPLOAD_DAILY_BYTES_SETTING, default).await
}

/// The largest file uploaded in parts: the `media_file_max_bytes` setting, else the plan's
/// default.
pub(in crate::api::v1) async fn file_max(ctx: &Ctx) -> Result<i64> {
    let default = ctx.plan().await.limits().file_upload_max;
    int_setting(ctx, FILE_UPLOAD_MAX_SETTING, default).await
}

/// An integer setting of [`INT_SETTINGS`], else `default`. A stored value out of range
/// (written before the check, or by hand) is logged and the default used.
pub(super) async fn int_setting(ctx: &Ctx, key: &str, default: i64) -> Result<i64> {
    let Some(text) = ctx.store.get_setting(key).await? else {
        return Ok(default);
    };
    let range = INT_SETTINGS
        .iter()
        .find(|s| s.key == key)
        .map_or(0..=i64::MAX, |s| s.min..=s.max);
    match text.trim().parse::<i64>() {
        Ok(n) if range.contains(&n) => Ok(n),
        _ => {
            worker::console_error!(
                "[{}] setting {key} is not an integer in range; using the default {default}",
                ctx.request_id.as_str()
            );
            Ok(default)
        }
    }
}

/// Reserves `bytes` of today's upload cap before anything goes to R2; the day reserved on.
/// A refusal is a Worker log line, a system log entry at most once a minute per caller
/// (`v1::log_refusal`), and an error carrying the cap, what is left today and when it resets.
pub(in crate::api::v1) async fn reserve(ctx: &Ctx, p: &Principal, bytes: i64) -> Result<i64> {
    let day = ctx.now.div_euclid(DAY_MS);
    let cap = daily_cap(ctx).await?;
    if ctx.store.reserve_upload_bytes(day, bytes, cap).await? {
        return Ok(day);
    }
    let used = ctx.store.upload_bytes(day).await?;
    worker::console_log!(
        "[{}] media.daily_quota {bytes} bytes, {used} of {cap} used",
        ctx.request_id.as_str()
    );
    super::super::log_refusal(ctx, p, ErrorCode::UploadQuota, UPLOAD_DAILY_BYTES_SETTING).await;
    Err(Error::new(
        ErrorCode::UploadQuota,
        format!("{bytes} bytes would pass the daily cap {cap} ({used} used today)"),
    )
    .with_number("limit_bytes", cap)
    .with_number("left_bytes", cap.saturating_sub(used).max(0))
    .with_number("resets_at", (day + 1).saturating_mul(DAY_MS)))
}

/// `GET /api/v1/media/usage`: today's use of the cap, from the same `daily_cap` the upload path
/// applies, and the largest file and part size of an upload in parts. Three D1 reads: the two
/// settings, then one `upload_usage` row by primary key.
pub async fn usage(ctx: &Ctx) -> Result<Reply> {
    let day = ctx.now.div_euclid(DAY_MS);
    let limit = daily_cap(ctx).await?;
    let file_max_bytes = file_max(ctx).await?;
    let used = ctx.store.upload_bytes(day).await?;
    Ok(Reply::json(
        200,
        object(&[
            ("used_bytes", Out::Int(used)),
            ("limit_bytes", Out::Int(limit)),
            ("left_bytes", Out::Int(limit.saturating_sub(used).max(0))),
            ("resets_at", Out::Int((day + 1).saturating_mul(DAY_MS))),
            ("file_max_bytes", Out::Int(file_max_bytes)),
            (
                "part_bytes",
                Out::Int(i64::try_from(UPLOAD_PART_BYTES).unwrap_or(i64::MAX)),
            ),
        ]),
    ))
}

/// Gives back a reservation whose R2 put stored nothing. Bytes reserved for an object that
/// was stored and later removed (a lost race, a failed row) stay counted: conservative, and
/// those paths are rare.
pub(in crate::api::v1) async fn release<S: MediaStore>(store: &S, rid: &str, day: i64, bytes: i64) {
    if let Err(e) = store.release_upload_bytes(day, bytes).await {
        worker::console_error!(
            "[{rid}] upload cap: releasing {bytes} bytes of day {day} failed: {e}"
        );
    }
}
