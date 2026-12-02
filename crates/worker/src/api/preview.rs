//! `POST /api/preview`: the page a draft would publish as, rendered with the site's theme and
//! options (docs/ARCHITECTURE.md, Editor, Preview). The editor posts its unsaved text as a form
//! into a sandboxed frame, so nothing is saved and the answer is a page, not JSON.

use plumblog_model::api::MAX_POST_BODY;
use plumblog_model::{Error, ErrorCode, Permission, Result};
use worker::url::form_urlencoded;

use super::{Ctx, Principal, Raw, Reply};

pub const PATH: &str = "/api/preview";

/// A form body percent-encodes every non-ASCII byte as three, so a post that fits
/// [`MAX_POST_BODY`] as JSON (a Vietnamese one is mostly multi-byte letters) fits three times it.
pub const MAX_BODY: usize = 3 * MAX_POST_BODY;

/// The preview page runs no script even if opened outside the editor's frame, and only the
/// admin may frame it. `allow-same-origin` keeps the site's origin so the theme's fonts pass
/// their CORS check; scripts stay off (`sandbox` without `allow-scripts`, and `script-src`).
pub const CSP: &str = "sandbox allow-same-origin; script-src 'none'; frame-ancestors 'self'";

/// Renders the form's `title`, `body` and `lang` (empty: the site's language). Anyone who may
/// write a post may preview one; a reader or anonymous caller gets the API's JSON error, which
/// the editor tells apart from a page by its content type.
///
/// # Errors
/// `Unauthenticated`/`Forbidden` without `post.write`; `Internal` when the theme or a store
/// read fails (the detail is logged with the request id).
pub async fn handle(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let (mut title, mut markdown, mut lang) = (String::new(), String::new(), String::new());
    for (k, v) in form_urlencoded::parse(body) {
        match k.as_ref() {
            "title" => title = v.into_owned(),
            "body" => markdown = v.into_owned(),
            "lang" => lang = v.into_owned(),
            _ => {}
        }
    }
    let db = crate::pages::db_source(&ctx.store);
    let started = worker::Date::now().as_millis();
    let html = crate::pages::preview(&db, &db, &title, &markdown, &lang, ctx.now / 1000)
        .await
        .map_err(|d| Error::new(ErrorCode::Internal, format!("preview: {d}")))?;
    // As on reader pages: the render cost of a long draft, for measurement.
    let ms = worker::Date::now().as_millis().saturating_sub(started);
    let bytes = html.into_bytes();
    Ok(Reply::raw(Raw {
        length: bytes.len() as u64,
        body: worker::ResponseBody::Body(bytes),
        mime: "text/html; charset=utf-8".to_owned(),
        page: Some(ms),
    }))
}
