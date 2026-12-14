//! What saving `site_logo` or `site_logo_dark` adds to the value rule: an uploaded item must
//! be a picture a header can show, and its pixel size is recorded beside it
//! (`plumblog_model::logo`), so pages can print `width` and `height`.

use plumblog_model::logo::{
    LOGO_MIMES, LOGO_SETTINGS, LOGO_SIZE_SETTINGS, SVG_HEAD_BYTES, media_id, size_record, svg_size,
};
use plumblog_model::{Error, ErrorCode, MediaId, Result};
use plumblog_store::{MediaStore as _, SettingsStore as _};
use worker::Range;

use super::super::invalid;
use crate::api::Ctx;
use crate::api::body::{json_string, quote};

fn slot(key: &str) -> Option<usize> {
    LOGO_SETTINGS.iter().position(|k| *k == key)
}

/// Checks the item a logo setting names and writes its size record; other keys pass. An https
/// address, or a path to no item, is stored as it is, with no size (as `site_icon`).
pub(super) async fn record_size(ctx: &Ctx, key: &str, value: &str) -> Result<()> {
    let Some(i) = slot(key) else {
        return Ok(());
    };
    let Some(url) = json_string(value) else {
        return Ok(());
    };
    match size_of(ctx, &url).await? {
        Some(size) => {
            let record = quote(&size_record(&url, size));
            ctx.store
                .put_setting(LOGO_SIZE_SETTINGS[i], &record, ctx.now)
                .await
        }
        None => ctx.store.delete_setting(LOGO_SIZE_SETTINGS[i]).await,
    }
}

/// Drops the size record of a deleted logo setting; other keys pass.
pub(super) async fn forget_size(ctx: &Ctx, key: &str) -> Result<()> {
    match slot(key) {
        Some(i) => ctx.store.delete_setting(LOGO_SIZE_SETTINGS[i]).await,
        None => Ok(()),
    }
}

async fn size_of(ctx: &Ctx, url: &str) -> Result<Option<(u32, u32)>> {
    let Some(id) = media_id(url) else {
        return Ok(None);
    };
    let m = match ctx.store.get_media(MediaId(id)).await {
        Ok(m) => m,
        Err(e) if e.code == ErrorCode::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !LOGO_MIMES.contains(&m.mime.as_str()) {
        return Err(invalid("value", "an SVG, PNG, WebP or JPEG picture"));
    }
    if m.mime != "image/svg+xml" {
        return Ok(u32::try_from(m.width)
            .ok()
            .zip(u32::try_from(m.height).ok()));
    }
    // An SVG is stored as a file, with no pixel size in its row: read it from the file.
    let failed =
        |e: worker::Error| Error::new(ErrorCode::Storage, format!("R2 get {}: {e}", m.r2_key));
    let object = ctx
        .env
        .bucket("MEDIA")
        .map_err(failed)?
        .get(m.r2_key.clone())
        .range(Range::Prefix {
            length: SVG_HEAD_BYTES.min(u64::try_from(m.bytes).unwrap_or(SVG_HEAD_BYTES).max(1)),
        })
        .execute()
        .await
        .map_err(failed)?;
    let Some(body) = object.as_ref().and_then(worker::Object::body) else {
        worker::console_warn!(
            "[{}] logo.object_missing key={}: saved with no size",
            ctx.request_id.as_str(),
            m.r2_key
        );
        return Ok(None);
    };
    Ok(svg_size(&body.bytes().await.map_err(failed)?))
}
