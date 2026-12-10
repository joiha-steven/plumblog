//! The site icon and manifest answers.

use super::db::Db;
use super::routes::Route;
use super::source::{ReaderSource, Settings};
use super::{CROSSED_ICON_CACHE, configured, core_text, err, failure, theme};
use super::{docs, routes};
use crate::d1::D1Store;
use crate::keys;
use worker::{Env, Headers, Response, Result};

/// Where the admin's PNG icon of `size` is kept (bucket `MEDIA`). One fixed key per size, so a
/// re-upload replaces it. `blog backup` copies only what the `media` table lists, so it has no
/// copy of these; `blog restore` removes the hash rows with them, and the site serves its SVG
/// owner's icon without PNGs until the owner next opens Settings, which draws them again.
#[must_use]
pub fn icon_png_key(size: u16) -> String {
    format!("site/icon-{size}.png")
}

/// The R2 object metadata naming the inputs hash a stored PNG icon was drawn from.
pub const ICON_HASH_META: &str = "hash";

thread_local! {
    /// Keys already warned about in this isolate: a crossed icon is requested on every page
    /// view until Settings redraws it, and one line per isolate says enough. Never cleared, so a
    /// long-lived isolate logs a later crossing of the same size only once too: acceptable, as
    /// the status the admin reads reports every stale size, and the set holds at most three keys.
    static CROSSED_WARNED: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::default();
}

/// The answer to a PNG icon route that `route` found current (`hash`), and whether the edge may
/// keep it. The stored object carrying that hash is the icon. One carrying another hash (two
/// tabs uploading while the inputs changed, so row and object were written in crossed order) is
/// still a picture of this site's icon: it is served with a one-minute cache, kept nowhere, and
/// warned about once, since the page links it and a 404 would show a broken icon; the status
/// reports the size stale, so the next Settings visit redraws it. Only a missing object (an
/// upload lost between its R2 put and its hash row) is a 404 that nothing keeps, and a warning.
pub(super) async fn icon_answer(
    env: &Env,
    path: &str,
    hash: &str,
    status: u16,
    h: Headers,
) -> Result<(Response, bool)> {
    let size = match routes::parse(path) {
        Route::IconPng(size) if status == 200 => size,
        _ => {
            return Ok((
                failure(&format!("png outcome on {path} status={status}")),
                false,
            ));
        }
    };
    // No hash: the plumblog mark (no `site_icon`), a static asset of this deploy.
    if hash.is_empty() {
        crate::subrequests::count();
        // The host is ignored by the assets binding; only the path picks the file.
        let url = format!("https://assets.invalid/_icon/site-{size}.png");
        let mut file = env.assets("ASSETS")?.fetch(url, None).await?;
        if file.status_code() != 200 {
            let why = format!("icon {path}: asset: HTTP {}", file.status_code());
            return Ok((failure(&why), false));
        }
        let png = file.bytes().await?;
        return Ok((Response::from_bytes(png)?.with_headers(h), true));
    }
    let key = icon_png_key(size);
    let object = env.bucket("MEDIA")?.get(&key).execute().await?;
    let found = match &object {
        Some(o) => o
            .custom_metadata()
            .ok()
            .and_then(|m| m.get(ICON_HASH_META).cloned()),
        None => None,
    };
    let crossed = object.is_some() && found.as_deref() != Some(hash);
    if crossed {
        let first = CROSSED_WARNED.with(|w| w.borrow_mut().insert(key.clone()));
        if first {
            worker::console_warn!(
                "pages: icon.png_crossed path={path} key={key} want_hash={hash} object_hash={found:?}: \
                 serving it for 60 s until the admin draws it again (Settings)"
            );
        }
    }
    let bytes = if let Some(b) = object.as_ref().and_then(worker::Object::body) {
        Some(b.bytes().await?)
    } else {
        worker::console_warn!(
            "pages: icon.png_missing path={path} key={key} want_hash={hash}: \
             answering 404 until the admin uploads it again (Settings)"
        );
        None
    };
    let Some(bytes) = bytes else {
        let nf = Headers::new();
        nf.set("content-type", "text/plain; charset=utf-8")?;
        nf.set("cache-control", "no-store")?;
        let resp = Response::ok(core_text("en", keys::PAGE_NOT_FOUND))?
            .with_status(404)
            .with_headers(nf);
        return Ok((resp, false));
    };
    h.set("content-type", docs::PNG)?;
    if crossed {
        // Not the inputs the ETag names: no validator, a short life, and no edge copy.
        h.delete("etag")?;
        h.set("cache-control", CROSSED_ICON_CACHE)?;
    }
    Ok((Response::from_bytes(bytes)?.with_headers(h), !crossed))
}

/// The PNG icon inputs of this site, read as a page render reads them: what `GET
/// /api/v1/site/icons` answers.
///
/// # Errors
/// The theme, its options or the settings could not be read; a hash from defaults would name
/// other inputs than the pages use, so there is no partial answer.
pub async fn icon_status(
    store: &D1Store,
) -> std::result::Result<(docs::IconPngs, Settings), String> {
    let base = theme().map_err(|e| format!("theme: {e}"))?;
    let db = Db(store);
    let (theme, complete) = configured(&base, &db).await?;
    if !complete {
        return Err("theme options unreadable".to_owned());
    }
    let settings = db.settings().await.map_err(err)?;
    Ok((docs::icon_pngs(&theme, &settings), settings))
}
