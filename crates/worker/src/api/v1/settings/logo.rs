//! What saving `site_logo` or `site_logo_dark` adds to the value rule: an uploaded item must
//! be a picture a header can show, and a raster picture's pixel size is recorded beside it
//! (`plumblog_model::logo`), so pages can print `width` and `height`.

use plumblog_model::logo::{LOGO_MIMES, LOGO_SETTINGS, LOGO_SIZE_SETTINGS, media_id, size_record};
use plumblog_model::site_image::{own_media_path, site_image_ok};
use plumblog_model::{ErrorCode, MediaId, Result};
use plumblog_store::{MediaStore as _, ORIGIN_KEY, SettingsStore as _};

use super::super::invalid;
use crate::api::Ctx;
use crate::api::body::{json_string, quote};

fn slot(key: &str) -> Option<usize> {
    LOGO_SETTINGS.iter().position(|k| *k == key)
}

/// What a site image setting stores (JSON in, JSON out): the rule the reader reads it with, so
/// what is stored is always shown, and our own media's full address cut to its path.
pub(super) async fn image_value(ctx: &Ctx, value: &str) -> Result<String> {
    let text = json_string(value).ok_or_else(|| invalid("value", "a string"))?;
    if !site_image_ok(&text) {
        return Err(invalid("value", "a /media/... path or an https URL"));
    }
    let origin = ctx.store.get_setting(ORIGIN_KEY).await?;
    let origin = origin.and_then(|v| json_string(&v)).unwrap_or_default();
    Ok(own_media_path(&text, &origin).map_or_else(|| value.to_owned(), quote))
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
    // An SVG is stored as a file, with no pixel size in its row: none is recorded.
    Ok((m.mime != "image/svg+xml")
        .then(|| {
            u32::try_from(m.width)
                .ok()
                .zip(u32::try_from(m.height).ok())
        })
        .flatten())
}
