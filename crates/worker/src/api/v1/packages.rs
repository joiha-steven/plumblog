//! Installing themes and plugins into R2 and activating them without a deploy (issue #456;
//! owner only, `theme.manage` and, for plugins, `plugin.manage`; the route table and
//! `api::handle` check access, body caps and CSRF before this runs). The work is the lazy JS
//! module `packages` (`crates/worker/js/packages-api.mjs`, [`crate::lazy_js`]), so its code
//! costs neither wasm size nor a cold start elsewhere. The wasm keeps one step: an install's
//! document is loaded here as the site would load it ([`checked`]: templates, options, styles,
//! the contract `api` range; a plugin's partials and `package_problems`), which only the Rust
//! engine can do, so a package that cannot run is refused before anything is stored.

use plumblog_auth::Crypto;
use plumblog_auth::base64url::hex;
use plumblog_model::api::RouteId;
use plumblog_model::package_store::{MAX_THEME_UPLOAD, PackageKind, PackageRef};
use plumblog_model::plan::Plan;
use plumblog_model::plugin_server::PluginPlan;
use plumblog_model::{Error, ErrorCode, Permission, Result};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_render::{DocumentHead, PushedPlugin, PushedTheme};
use worker::js_sys::{JSON, Object, Reflect, Uint8Array};
use worker::wasm_bindgen::JsValue;
use worker::web_sys::ReadableStream;

use super::Input;
use crate::api::{Ctx, Principal, Reply};
use crate::lazy_js;
use crate::pages::source;

const _: () = assert!(MAX_DOCUMENT < MAX_THEME_UPLOAD);

fn package_invalid(detail: impl Into<String>) -> Error {
    Error::new(ErrorCode::PackageInvalid, detail)
}

pub(super) fn set(o: &Object, key: &str, v: &JsValue) {
    let _ = Reflect::set(o, &key.into(), v);
}

/// The document as sent: the push document plus `id`, checked as a push and as a package of
/// `kind`, and loaded as the site would load it. The module checks the same rules again before
/// storing.
pub(super) async fn checked(ctx: &Ctx, body: &[u8], kind: PackageKind) -> Result<()> {
    let text = std::str::from_utf8(body).map_err(|_| package_invalid("the body is not UTF-8"))?;
    // Only `id` and `kind`: the document is parsed once more below, as its kind.
    let head = DocumentHead::parse(text).map_err(package_invalid)?;
    let id = head.id.as_deref().unwrap_or_default();
    let pid = plumblog_model::package::PackageId::parse(id)
        .map_err(|e| package_invalid(format!("id {id:?} is not <author>/<name>: {e:?}")))?;
    let sent = head.kind.as_deref().unwrap_or("theme");
    if PackageKind::parse(sent) != Some(kind) {
        return Err(package_invalid(format!(
            "document: kind {sent:?} is not a {}",
            kind.as_str()
        )));
    }
    match kind {
        PackageKind::Theme => {
            let doc = PushedTheme::parse(text, &pid.name).map_err(package_invalid)?;
            let r = package_ref(kind, id, &doc.version, &doc.hash)?;
            hash_matches(ctx, &doc.hash, &doc.hash_input()).await?;
            crate::theme_runtime::load_theme(&pid.name, &doc, &r.assets_url())
                .map_err(package_invalid)?;
            // A new install must declare its inline scripts; a theme already installed is not
            // checked again when it loads.
            let said: Vec<String> = plumblog_render::theme_inline_problems(&doc)
                .iter()
                .map(ToString::to_string)
                .collect();
            if !said.is_empty() {
                return Err(package_invalid(said.join("; ")));
            }
        }
        PackageKind::Plugin => {
            let doc = PushedPlugin::parse(text, &pid.name).map_err(package_invalid)?;
            let r = package_ref(kind, id, &doc.version, &doc.hash)?;
            hash_matches(ctx, &doc.hash, &doc.hash_input()).await?;
            let bundled: Vec<&str> = source::PLUGIN_FILES.iter().map(|(n, _)| *n).collect();
            let plugin =
                crate::plugin_package::check_parsed(&r, &doc, &bundled).map_err(package_invalid)?;
            let needs_paid = plugin
                .declared_server()
                .is_some_and(|m| m.plan == PluginPlan::Paid);
            if needs_paid && ctx.plan().await == Plan::Free {
                return Err(super::plugin_parts::plan_refusal(&pid.name));
            }
        }
    }
    Ok(())
}

fn package_ref(kind: PackageKind, id: &str, version: &str, hash: &str) -> Result<PackageRef> {
    PackageRef::new(kind, id, version, hash)
        .ok_or_else(|| package_invalid(format!("version {version:?} is not semver")))
}

async fn hash_matches(ctx: &Ctx, hash: &str, input: &[u8]) -> Result<()> {
    let got = hex(&ctx.crypto.sha256(input).await?);
    if got != hash {
        return Err(package_invalid(format!(
            "hash {hash} does not match the content ({got})"
        )));
    }
    Ok(())
}

/// The buffered package routes: `GET /api/v1/packages`, `PUT .../blobs/{sha}`, `POST .../themes`,
/// `PUT .../themes/active`, `PUT .../plugins/active` and `DELETE .../{themes|plugins}/{author}/{name}/{version}`.
///
/// # Errors
/// The module's refusal as its code (`package.invalid`, `package.incomplete` with `missing`,
/// `package.in_use`, `package.hosts_added` with `hosts`, `store.conflict`, `store.not_found`, `input.invalid`, `store.failed`), an install the theme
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
        RouteId::PackagePluginActivate => ("plugin_activate", 200),
        RouteId::PackageThemeRemove | RouteId::PackagePluginRemove => ("remove", 200),
        // Its body is a stream: `dispatch_part` hands it to [`zip`], never this buffered path.
        RouteId::PackageZipInstall => {
            return Err(Error::new(
                ErrorCode::Internal,
                "the package zip route reached the buffered dispatch",
            ));
        }
        _ => ("list", 200),
    };
    let forgot = id == RouteId::PackagePluginRemove
        && crate::plugin_events::before_remove(ctx, p, input).await?;
    if route == "theme_post" {
        checked(ctx, &body, PackageKind::Theme).await?;
    }
    // Built from scratch: the route and its checked fields, never the request's headers.
    let (params, json) = (Object::new(), Object::new());
    for name in ["sha", "author", "name", "version"] {
        if let Some(v) = input.str(name) {
            set(&params, name, &v.into());
        }
    }
    let kind = match id {
        RouteId::PackagePluginRemove => PackageKind::Plugin,
        _ => PackageKind::Theme,
    };
    set(&params, "kind", &kind.as_str().into());
    for name in ["id", "version", "default", "off"] {
        if let Some(v) = input.json(name).and_then(|j| JSON::parse(&j).ok()) {
            set(&json, name, &v);
        }
    }
    // A plugin version switched on by hand may add outside hosts or permissions: the owner's yes,
    // checked as the update route checks it (decision 2026-12-10-plugin-use-hosts).
    if id == RouteId::PackagePluginActivate {
        set(
            &json,
            "accept_hosts",
            &super::package_update::accepted_hosts(input)?,
        );
        set(
            &json,
            "accept_permissions",
            &super::package_update::accepted_permissions(input)?,
        );
    }
    let handed = Object::new();
    set(&handed, "route", &route.into());
    set(&handed, "params", &params);
    set(&handed, "json", &json);
    // The body the route table capped, as bytes: the wasm already holds it (an install's
    // document was loaded above), so it is not streamed.
    set(&handed, "body", &Uint8Array::from(body.as_slice()).into());
    // Test builds: the binding calls of a Use, as `package.update_calls` counts an update's.
    #[cfg(feature = "contract-tests")]
    if id == RouteId::PackageThemeActivate {
        worker::console_log!("package.use_calls start={}", crate::subrequests::total());
    }
    let token = super::plugin_parts::token(p, input)?;
    // The plugin a Use switches: a changed server part rebuilds the jobs Worker.
    let used = match input
        .json("id")
        .and_then(|j| serde_json::from_str::<String>(&j).ok())
    {
        Some(full) if id == RouteId::PackagePluginActivate => {
            Some(super::plugin_parts::watch(ctx, &full).await?)
        }
        _ => None,
    };
    let out = module(ctx, &handed, None).await?;
    super::plugin_parts::settle(ctx, p, used, &out, token).await?;
    // `activated`: a package theme made active by hand is tried on the site's pages and not
    // kept when they fail (package_use.rs).
    if id == RouteId::PackageThemeActivate
        && let Some(reference) = lazy_js::field(&out, "activated").as_string()
    {
        return super::package_use::tried(ctx, p, &out, &reference).await;
    }
    let reply = lazy_js::answer(ctx, p, &out, ok, &[]).await;
    let reply = super::package_remove::interrupted(
        reply,
        forgot,
        &format!(
            "{}/{}",
            input.str("author").unwrap_or_default(),
            input.str("name").unwrap_or_default()
        ),
        input.str("version").unwrap_or_default(),
    )?;
    Ok(if ok == 204 { Reply::empty() } else { reply })
}

pub(super) async fn module(
    ctx: &Ctx,
    input: &Object,
    body: Option<ReadableStream>,
) -> Result<JsValue> {
    lazy_js::call(&ctx.env, "packages", input, body)
        .await
        .map_err(|e| Error::new(ErrorCode::Internal, format!("packages module: {e}")))
}

/// `POST /api/v1/packages/zip`, its body a stream the wasm never reads (the route table checked
/// `Content-Length` against the cap first; the module counts the stream again). The module reads
/// and verifies the zip, checks the key pin and stores the files (`zip_open`); the document is
/// then loaded here as [`checked`] loads a sent one, of the kind the zip says, and installed
/// (`zip_post`) with that kind and the signer `zip_open` found.
///
/// # Errors
/// As [`handle`], `package.invalid` with `reason` (a zip rule, `blog theme verify`'s names),
/// `package.key_changed`, or `auth.forbidden` for a plugin without `plugin.manage`.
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
    let kind = lazy_js::field(&out, "kind")
        .as_string()
        .and_then(|k| PackageKind::parse(&k))
        .ok_or_else(|| Error::new(ErrorCode::Internal, "packages module: no kind"))?;
    if kind == PackageKind::Plugin {
        p.require(Permission::ManagePlugins)?;
    }
    checked(ctx, document.as_bytes(), kind).await?;
    let (post, json) = (Object::new(), Object::new());
    set(&json, "signer", &lazy_js::field(&out, "signer"));
    set(&json, "kind", &kind.as_str().into());
    set(&post, "route", &"zip_post".into());
    set(&post, "json", &json);
    set(&post, "body", &Uint8Array::from(document.as_bytes()).into());
    let out = module(ctx, &post, None).await?;
    lazy_js::answer(ctx, p, &out, 201, &[]).await
}
