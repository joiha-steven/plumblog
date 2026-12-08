//! Installing themes into R2 and activating them without a deploy (issue #456; owner only,
//! `theme.manage`; the route table and `api::handle` check access, body caps and CSRF before
//! this runs). The work is the lazy JS module `packages` (`crates/worker/js/packages-api.mjs`,
//! [`crate::lazy_js`]), so its code costs neither wasm size nor a cold start elsewhere. The wasm
//! keeps one step: an install's document is loaded here as the site would load it
//! ([`checked`]: templates, options, styles, the contract `api` range), which only the Rust
//! theme engine can do, so a theme that cannot run is refused before anything is stored.

use plumblog_auth::Crypto;
use plumblog_auth::base64url::hex;
use plumblog_model::api::RouteId;
use plumblog_model::package_store::{MAX_THEME_UPLOAD, PackageKind, ThemeRef};
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_render::PushedTheme;
use plumblog_render::pushed::MAX_DOCUMENT;
use worker::js_sys::{JSON, Object, Reflect, Uint8Array};
use worker::wasm_bindgen::JsValue;
use worker::web_sys::ReadableStream;

use super::Input;
use crate::api::{Ctx, Principal, Reply};
use crate::lazy_js;

const _: () = assert!(MAX_DOCUMENT < MAX_THEME_UPLOAD);

fn package_invalid(detail: impl Into<String>) -> Error {
    Error::new(ErrorCode::PackageInvalid, detail)
}

fn set(o: &Object, key: &str, v: &JsValue) {
    let _ = Reflect::set(o, &key.into(), v);
}

/// The document as sent: the push document plus `id`, checked as a push and as a package, and
/// loaded as the site would load it. The module checks the same rules again before storing.
async fn checked(ctx: &Ctx, body: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(body).map_err(|_| package_invalid("the body is not UTF-8"))?;
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| package_invalid(format!("theme.json: {e}")))?;
    let id = v
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let pid = plumblog_model::package::PackageId::parse(id)
        .map_err(|e| package_invalid(format!("id {id:?} is not <author>/<name>: {e:?}")))?;
    let doc = PushedTheme::parse(text, &pid.name).map_err(package_invalid)?;
    let r = ThemeRef::new(PackageKind::Theme, id, &doc.version, &doc.hash)
        .ok_or_else(|| package_invalid(format!("version {:?} is not semver", doc.version)))?;
    let hash = hex(&ctx.crypto.sha256(&doc.hash_input()).await?);
    if hash != doc.hash {
        return Err(package_invalid(format!(
            "hash {} does not match the content ({hash})",
            doc.hash
        )));
    }
    crate::theme_runtime::load_theme(&pid.name, &doc, &r.assets_url()).map_err(package_invalid)?;
    Ok(())
}

/// The four buffered package routes: `GET /api/v1/packages`, `PUT .../blobs/{sha}`, `POST .../themes`
/// and `PUT .../themes/active`.
///
/// # Errors
/// The module's refusal as its code (`package.invalid`, `package.incomplete` with `missing`,
/// `store.conflict`, `store.not_found`, `input.invalid`, `store.failed`), an install the theme
/// engine refuses, or `internal` when the module cannot be reached.
pub async fn handle(
    ctx: &Ctx,
    p: &Principal,
    id: RouteId,
    input: &Input,
    body: Vec<u8>,
) -> Result<Reply> {
    let (route, ok) = match id {
        RouteId::PackageBlobPut => ("blob_put", 204),
        RouteId::PackageThemeInstall => ("theme_post", 201),
        RouteId::PackageThemeActivate => ("activate", 200),
        _ => ("list", 200),
    };
    if route == "theme_post" {
        checked(ctx, &body).await?;
    }
    // Built from scratch: the route and its checked fields, never the request's headers.
    let (params, json) = (Object::new(), Object::new());
    if let Some(sha) = input.str("sha") {
        set(&params, "sha", &sha.into());
    }
    for name in ["id", "version", "default"] {
        if let Some(v) = input.json(name).and_then(|j| JSON::parse(&j).ok()) {
            set(&json, name, &v);
        }
    }
    let handed = Object::new();
    set(&handed, "route", &route.into());
    set(&handed, "params", &params);
    set(&handed, "json", &json);
    // The body the route table capped, as bytes: the wasm already holds it (an install's
    // document was loaded above), so it is not streamed.
    set(&handed, "body", &Uint8Array::from(body.as_slice()).into());
    let out = module(ctx, &handed, None).await?;
    let reply = lazy_js::answer(ctx, p, &out, ok, &[]).await?;
    Ok(if ok == 204 { Reply::empty() } else { reply })
}

async fn module(ctx: &Ctx, input: &Object, body: Option<ReadableStream>) -> Result<JsValue> {
    lazy_js::call(&ctx.env, "packages", input, body)
        .await
        .map_err(|e| Error::new(ErrorCode::Internal, format!("packages module: {e}")))
}

/// `POST /api/v1/packages/zip`, its body a stream the wasm never reads (the route table checked
/// `Content-Length` against the cap first; the module counts the stream again). The module reads
/// and verifies the zip, checks the key pin and stores the files (`zip_open`); the document is
/// then loaded here as [`checked`] loads a sent one, and installed (`zip_post`) with the signer
/// `zip_open` found.
///
/// # Errors
/// As [`handle`], and `package.invalid` with `reason` (a zip rule, `blog theme verify`'s names)
/// or `package.key_changed`.
pub async fn zip(ctx: &Ctx, p: &Principal, stream: ReadableStream) -> Result<Reply> {
    let open = Object::new();
    set(&open, "route", &"zip_open".into());
    let out = module(ctx, &open, Some(stream)).await?;
    if lazy_js::field(&out, "error").is_string() {
        return lazy_js::answer(ctx, p, &out, 201, &[]).await;
    }
    let document = lazy_js::field(&out, "document")
        .as_string()
        .ok_or_else(|| Error::new(ErrorCode::Internal, "packages module: no document"))?;
    checked(ctx, document.as_bytes()).await?;
    let (post, json) = (Object::new(), Object::new());
    set(&json, "signer", &lazy_js::field(&out, "signer"));
    set(&post, "route", &"zip_post".into());
    set(&post, "json", &json);
    set(&post, "body", &Uint8Array::from(document.as_bytes()).into());
    let out = module(ctx, &post, None).await?;
    lazy_js::answer(ctx, p, &out, 201, &[]).await
}
