//! `POST /api/v1/packages/update`: installs the update the daily check found for a package
//! (decisions 2026-12-10-package-update-install, 2026-12-10-plugin-updates). The body names only
//! the package (`kind`, `id`, `accept_unsigned`, `accept_hosts`, `accept_permissions`): the zip's address, SHA-256 and
//! size come from the check's cache, and the zip goes through the same path as an uploaded one
//! (`zip_open`: offer, signature, key pin and, for a plugin, the hosts it adds;
//! [`super::packages::checked`]: the load; `zip_post`: the row), so nothing is written before
//! every check passes. Its body is streamed from the publisher to the packages module unread
//! by the wasm. The installed version then replaces the one it updates (`update_finish`), which
//! becomes `previous`: a rollback is one click. A theme update is then tried on the site's own
//! pages (`package_smoke`) and switched back when one fails (decision 2026-12-10-update-auto-revert).

use plumblog_model::api::ANONYMITY_SETTING;
use plumblog_model::package::Version;
use plumblog_model::package_index::{Offer, RawOffer, check_any};
use plumblog_model::package_store::{MAX_FILE_BYTES, PackageKind};
use plumblog_model::{Error, ErrorCode, Permission, Result};
use plumblog_render::MAX_HOSTS;
use plumblog_store::{SettingsStore, anonymity};
use worker::js_sys::{Object, Uint8Array};
use worker::wasm_bindgen::{JsCast, JsValue};

use plumblog_syslog::EventKind;

use super::Input;
use super::package_smoke::{self, Smoke};
use super::packages::{checked, module, set};
use super::plugin_parts;
use crate::api::{Ctx, Principal, Reply};
use crate::d1::ThemeRow;
use crate::lazy_js;
use crate::package_updates::fetch::{Budget, FetchError, MAX_REDIRECTS, Wire, open_capped};
use crate::package_updates::plan;

/// `MAX_PERMISSIONS` of `packages-update.mjs`.
const MAX_PERMISSIONS: usize = 16;

/// What the module's `update_plan` answered, checked here.
struct Plan {
    from: String,
    offer: Offer,
    pinned: bool,
    /// The offered version already has a row (installed before, e.g. rolled back).
    tried: bool,
}

fn no_update(detail: impl Into<String>) -> Error {
    Error::new(ErrorCode::PackageNoUpdate, detail)
}

fn with_reason(code: ErrorCode, detail: &str, reason: &str) -> Error {
    Error::new(code, detail).with_extra("reason", serde_json::Value::from(reason).to_string())
}

pub(super) fn text(out: &JsValue, name: &str) -> Option<String> {
    lazy_js::field(out, name).as_string()
}

fn number(out: &JsValue, name: &str) -> Option<f64> {
    lazy_js::field(out, name).as_f64()
}

/// The version an update replaces, from the id's rows as the daily check picks it: the active
/// version, else the newest installed one.
fn in_place(kind: PackageKind, id: &str, rows: &JsValue) -> Option<String> {
    let rows: Vec<ThemeRow> = worker::js_sys::Array::from(rows)
        .iter()
        .filter_map(|r| {
            Some((
                id.to_owned(),
                text(&r, "version")?,
                text(&r, "hash")?,
                text(&r, "status")?,
            ))
        })
        .collect();
    plan::heads(kind, &rows)
        .into_iter()
        .next()
        .map(|h| h.version)
}

/// The cached offer, held to the rules the daily check applied: found for the version in place
/// (`now`), strictly newer than it (a stale cache can never downgrade), at an address
/// `check_update_url` accepts, with a sha256 and a size under the cap, for `kind`'s api.
fn offer_for(
    kind: PackageKind,
    id: &str,
    from: &str,
    now: Option<&str>,
    raw: &RawOffer,
) -> Result<Offer> {
    if now != Some(from) {
        return Err(no_update(format!(
            "{id}: the update was found for {from}, and {} is in place now; nothing changed",
            now.unwrap_or_default()
        )));
    }
    let active = Version::parse(from).map_err(|_| no_update(format!("{id}@{from}: not semver")))?;
    check_any(raw, &active, plan::apis(kind))
        .map_err(|why| no_update(format!("{id}: the cached offer fails `{}`", why.code())))
}

/// The module's plan for `id`, checked by [`offer_for`].
fn plan_of(kind: PackageKind, id: &str, out: &JsValue) -> Result<Plan> {
    let from = text(out, "from").unwrap_or_default();
    let now = in_place(kind, id, &lazy_js::field(out, "rows"));
    let u = lazy_js::field(out, "update");
    let size = number(&u, "size").filter(|n| n.fract() == 0.0 && *n > 0.0);
    let raw = RawOffer {
        version: text(&u, "version").unwrap_or_default(),
        url: text(&u, "url").unwrap_or_default(),
        sha256: text(&u, "sha256").unwrap_or_default(),
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a positive whole number, checked above"
        )]
        size: size.map_or(0, |n| n as u64),
        // The api range and `min_from` were held to this core when the offer was cached; the
        // cache does not keep them.
        api_min: plan::api(kind),
        api_max: plan::api(kind),
        min_from: None,
        changelog: String::new(),
    };
    let offer = offer_for(kind, id, &from, now.as_deref(), &raw)?;
    let tried = worker::js_sys::Array::from(&lazy_js::field(out, "rows"))
        .iter()
        .any(|r| text(&r, "version").as_deref() == Some(offer.version_text.as_str()));
    Ok(Plan {
        tried,
        from,
        offer,
        pinned: lazy_js::field(out, "pinned").as_bool() == Some(true),
    })
}

/// The rule that lets an update install without a click: the owner's yes cannot be asked, so
/// only a patch of the version in place (same major and minor) from the pinned author key. Both
/// refusals leave the update for a click (`package.no_update`, `package.update_unsigned`).
fn auto_rule(id: &str, plan: &Plan) -> Result<()> {
    if !plan.pinned {
        return Err(Error::new(
            ErrorCode::PackageUpdateUnsigned,
            format!("{id}: no author key is pinned to it, so it is updated by hand only"),
        ));
    }
    let patch = Version::parse(&plan.from)
        .is_ok_and(|from| plumblog_model::package_auto::patch_only(&from, &plan.offer.version));
    if !patch {
        return Err(no_update(format!(
            "{id}: {} is not a patch of {}, so it is updated by hand only",
            plan.offer.version_text, plan.from
        )));
    }
    // A version that has a row was installed before: if it was rolled back, installing it again
    // every day would flap the live theme. Only a click installs it again.
    if plan.tried {
        return Err(no_update(format!(
            "{id}: {} was installed before, so it is updated by hand only",
            plan.offer.version_text
        )));
    }
    Ok(())
}

/// A failed download as the API's error: a size the offer does not state is the zip's fault
/// (`package.invalid`), anything else the publisher's (`package.download_failed`).
fn download_error(e: FetchError) -> Error {
    match e {
        FetchError::TooBig => with_reason(
            ErrorCode::PackageInvalid,
            "the download is over the package size cap; nothing was stored",
            "size",
        ),
        e => with_reason(
            ErrorCode::PackageDownloadFailed,
            &format!("the update could not be downloaded: {}", e.code()),
            &e.code(),
        ),
    }
}

/// The document's `id` and `version` must be the requested id and the offered version: an
/// update never turns into another package. The module checked the zip's own fields already;
/// this holds the document that is installed.
fn same_package(document: &str, id: &str, version: &str) -> Result<()> {
    let doc: serde_json::Value = serde_json::from_str(document)
        .map_err(|_| with_reason(ErrorCode::PackageInvalid, "the document is not JSON", "id"))?;
    let field = |k: &str| {
        doc.get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    if field("id") != id {
        return Err(with_reason(
            ErrorCode::PackageInvalid,
            &format!(
                "the update is {:?}, not {id}; nothing was stored",
                field("id")
            ),
            "id",
        ));
    }
    if field("version") != version {
        return Err(with_reason(
            ErrorCode::PackageInvalid,
            &format!(
                "the update is version {:?}, not {version}",
                field("version")
            ),
            "version",
        ));
    }
    Ok(())
}

/// `accept_hosts`: absent (null), or the hostnames the owner said yes to after a
/// `package.hosts_added` (a version's browser and background hosts); anything else is refused
/// before any work. Also read by `PUT .../plugins/active` (packages.rs), which asks the same.
pub(super) fn accepted_hosts(input: &Input) -> Result<JsValue> {
    accepted(input, "accept_hosts", 2 * MAX_HOSTS)
}

/// `accept_permissions`: the same for what the background part may newly read.
pub(super) fn accepted_permissions(input: &Input) -> Result<JsValue> {
    accepted(input, "accept_permissions", MAX_PERMISSIONS)
}

fn accepted(input: &Input, name: &'static str, max: usize) -> Result<JsValue> {
    if !input.has(name) {
        return Ok(JsValue::NULL);
    }
    let bad = || {
        Error::new(
            ErrorCode::InvalidInput,
            format!("{name}: a list of at most {max} names"),
        )
        .at(name)
    };
    let list = input.strs(name).ok_or_else(bad)?;
    if list.len() > max || list.iter().any(|h| h.is_empty() || h.len() > 253) {
        return Err(bad());
    }
    Ok(list
        .iter()
        .map(|h| JsValue::from_str(h))
        .collect::<worker::js_sys::Array>()
        .into())
}

/// An object of string members.
fn strings(members: &[(&str, &str)]) -> Object {
    let o = Object::new();
    for (k, v) in members {
        set(&o, k, &(*v).into());
    }
    o
}

pub(super) fn call(route: &str, json: &Object) -> Object {
    let o = Object::new();
    set(&o, "route", &route.into());
    set(&o, "json", json);
    o
}

/// `POST /api/v1/packages/update` (the route table checked the session, `theme.manage`, CSRF
/// and the body's fields).
///
/// # Errors
/// `package.no_update`, `package.update_unsigned`, `package.download_failed` (with `reason`),
/// `package.invalid` (with `reason`: `size`, `hash`, `id`, `version`, or a zip rule),
/// `package.key_changed`, `package.hosts_added` (with `hosts`), `auth.forbidden` for a plugin
/// without `plugin.manage`, `package.revert_failed` when a theme update failed its smoke render
/// and switching back failed, or what the module and the install answer.
pub async fn install(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let kind = input
        .str("kind")
        .and_then(PackageKind::parse)
        .ok_or_else(|| Error::new(ErrorCode::InvalidInput, "kind: theme or plugin").at("kind"))?;
    if kind == PackageKind::Plugin {
        p.require(Permission::ManagePlugins)?;
    }
    let req = Req {
        kind,
        id: input.str("id").unwrap_or_default(),
        accept_unsigned: input.bool("accept_unsigned") == Some(true),
        accept_hosts: accepted_hosts(input)?,
        accept_permissions: accepted_permissions(input)?,
        token: plugin_parts::token(input),
        auto: false,
        planned: std::cell::RefCell::default(),
        stage: std::cell::Cell::default(),
    };
    run(ctx, p, &req).await
}

/// What one update asks for. `auto`: the scheduled run's own call (decision
/// 2026-12-11-package-auto-update), which holds the update to the automatic rule first.
struct Req<'a> {
    kind: PackageKind,
    id: &'a str,
    accept_unsigned: bool,
    accept_hosts: JsValue,
    accept_permissions: JsValue,
    /// The Cloudflare token pasted for a background part's deploy.
    token: Option<&'a str>,
    auto: bool,
    /// An automatic update's `(from, version)`, set once its plan is read, for the log line.
    planned: std::cell::RefCell<Option<(String, String)>>,
    /// Where an automatic update stopped: held before the download, or past the install.
    stage: std::cell::Cell<Stage>,
}

/// How far an automatic update got, for [`Auto`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Before,
    Held,
    Installed,
}

/// How a scheduled update ended.
pub enum Auto {
    /// Installed and in use (`reverted`: it failed its smoke render and the replaced version is
    /// in use again).
    Installed {
        from: String,
        version: String,
        reverted: bool,
    },
    /// Not the automatic kind of update (none cached, not a patch, no pinned key): left for a click.
    Manual,
    /// Refused, nothing changed. `version`: the one offered, empty when refused before the plan.
    Refused { error: Error, version: String },
    /// Left for the owner's click before anything was fetched: it redeploys a running background
    /// part, which needs the owner's Cloudflare token.
    Held { from: String, version: String },
    /// Installed, then put back by a failure after it (a background part's redeploy, say).
    Undone { error: Error, version: String },
}

/// The scheduled run's update of one package (a plugin only with no new hosts or permissions:
/// both accepted sets are empty), as a click would make it, through the same checks, load, activation and
/// smoke render ([`run`]). `p` is [`Principal::Auto`].
pub async fn install_auto(ctx: &Ctx, p: &Principal, kind: PackageKind, id: &str) -> Auto {
    let req = Req {
        kind,
        id,
        accept_unsigned: false,
        accept_hosts: worker::js_sys::Array::new().into(),
        accept_permissions: worker::js_sys::Array::new().into(),
        token: None,
        auto: true,
        planned: std::cell::RefCell::default(),
        stage: std::cell::Cell::default(),
    };
    let ran = run(ctx, p, &req).await;
    let (from, version) = req.planned.take().unwrap_or_default();
    match (ran, req.stage.get()) {
        (Err(_), Stage::Held) => Auto::Held { from, version },
        (Err(error), Stage::Installed) => Auto::Undone { error, version },
        (ran, _) => auto_end(ran, from, version),
    }
}

fn auto_end(ran: Result<Reply>, from: String, version: String) -> Auto {
    match ran {
        Ok(reply) => Auto::Installed {
            from,
            version,
            reverted: reply
                .body
                .as_deref()
                .is_some_and(|b| b.contains("\"reverted\":{")),
        },
        Err(e)
            if matches!(
                e.code,
                ErrorCode::PackageNoUpdate | ErrorCode::PackageUpdateUnsigned | ErrorCode::NotFound
            ) =>
        {
            Auto::Manual
        }
        Err(error) => Auto::Refused { error, version },
    }
}

/// What the module holds the downloaded zip to: the offer, the version replaced and the
/// owner's accepted additions.
fn expectation(req: &Req<'_>, plan: &Plan) -> Object {
    let expect = strings(&[
        ("kind", req.kind.as_str()),
        ("id", req.id),
        ("version", &plan.offer.version_text),
        ("sha256", &plan.offer.sha256),
        // The module compares a plugin's hosts and permissions with those of `from` (the
        // version replaced) before it stores a file: what is added needs exactly this yes.
        ("from", &plan.from),
    ]);
    #[expect(
        clippy::cast_precision_loss,
        reason = "at most 25 MiB, exact in an f64"
    )]
    set(&expect, "size", &(plan.offer.size as f64).into());
    set(&expect, "accept_hosts", &req.accept_hosts);
    set(&expect, "accept_permissions", &req.accept_permissions);
    expect
}

async fn run(ctx: &Ctx, p: &Principal, req: &Req<'_>) -> Result<Reply> {
    #[cfg(feature = "contract-tests")]
    worker::console_log!("package.update_calls start={}", crate::subrequests::total());
    let (kind, id) = (req.kind, req.id);
    // The zip is fetched from the publisher's own host: that call would tell it this site exists,
    // which anonymity mode never allows (the daily check is off then too).
    let anonymous = ctx.store.get_setting(ANONYMITY_SETTING).await?;
    if anonymity::is_on(anonymous.as_deref()) {
        return Err(Error::new(
            ErrorCode::AnonymityOn,
            "updates of installed packages are fetched from their publisher: off in anonymity mode",
        ));
    }
    let ask = Object::new();
    set(&ask, "kind", &kind.as_str().into());
    set(&ask, "id", &id.into());
    let out = module(ctx, &call("update_plan", &ask), None).await?;
    if lazy_js::field(&out, "error").is_string() {
        return lazy_js::answer(ctx, p, &out, 200, &[]).await;
    }
    let plan = plan_of(kind, id, &out)?;
    if req.auto {
        auto_rule(id, &plan)?;
        *req.planned.borrow_mut() = Some((plan.from.clone(), plan.offer.version_text.clone()));
        let version = &plan.offer.version_text;
        if kind == PackageKind::Plugin && plugin_parts::needs_click(ctx, id, version).await? {
            req.stage.set(Stage::Held);
            return Err(Error::new(
                ErrorCode::UpdateTokenMissing,
                "held for a click",
            ));
        }
    }
    if !plan.pinned && !req.accept_unsigned {
        return Err(Error::new(
            ErrorCode::PackageUpdateUnsigned,
            format!("{id}: no author key is pinned to it; send accept_unsigned to update anyway"),
        ));
    }
    let wire = Wire::new(|n| {
        ctx.env
            .var(n)
            .ok()
            .map(|v| v.to_string())
            .filter(|s| !s.is_empty())
    });
    // The first address and each redirect: nothing else is fetched here.
    let hops = u32::try_from(MAX_REDIRECTS + 1).unwrap_or(u32::MAX);
    let mut budget = Budget::new(hops, 0);
    let (stream, length) = open_capped(&wire, &plan.offer.url, MAX_FILE_BYTES, &mut budget)
        .await
        .map_err(download_error)?;
    if u64::try_from(length).ok() != Some(plan.offer.size) {
        let _ = stream.cancel();
        return Err(with_reason(
            ErrorCode::PackageInvalid,
            &format!(
                "the download says {length} bytes, the update offer {}; nothing was stored",
                plan.offer.size
            ),
            "size",
        ));
    }
    let expect = expectation(req, &plan);
    let json = Object::new();
    set(&json, "expect", &expect);
    let out = module(ctx, &call("zip_open", &json), Some(stream)).await?;
    if lazy_js::field(&out, "error").is_string() {
        return lazy_js::answer(ctx, p, &out, 200, &[]).await;
    }
    let document = text(&out, "document")
        .ok_or_else(|| Error::new(ErrorCode::Internal, "packages module: no document"))?;
    same_package(&document, id, &plan.offer.version_text)?;
    checked(ctx, document.as_bytes(), kind).await?;
    // A changed server part rebuilds the jobs Worker once the new version is in use.
    let used = match kind {
        PackageKind::Plugin => Some(plugin_parts::watch(ctx, id).await?),
        PackageKind::Theme => None,
    };
    let post = Object::new();
    set(&post, "signer", &lazy_js::field(&out, "signer"));
    set(&post, "kind", &kind.as_str().into());
    let post = call("zip_post", &post);
    set(&post, "body", &Uint8Array::from(document.as_bytes()).into());
    let out = module(ctx, &post, None).await?;
    if lazy_js::field(&out, "error").is_string() {
        return lazy_js::answer(ctx, p, &out, 200, &[]).await;
    }
    let finish = strings(&[
        ("kind", kind.as_str()),
        ("id", id),
        ("version", plan.offer.version_text.as_str()),
        ("from", plan.from.as_str()),
    ]);
    let out = module(ctx, &call("update_finish", &finish), None).await?;
    req.stage.set(Stage::Installed);
    plugin_parts::settle(ctx, p, used, &out, req.token).await?;
    // `activated`: the update's reference when it became active. Only a theme is tried: a
    // plugin partial that fails is left out of the page and logged as `plugin.broken`.
    match text(&out, "activated").filter(|_| kind == PackageKind::Theme) {
        Some(reference) => tried(ctx, p, &out, &plan, id, &reference).await,
        None => lazy_js::answer(ctx, p, &out, 200, &[]).await,
    }
}

/// The answer to a theme update made active as `reference`: `out` (`update_finish`'s) when its
/// smoke render passed or could not conclude, else the switch back ([`revert`]).
async fn tried(
    ctx: &Ctx,
    p: &Principal,
    out: &JsValue,
    plan: &Plan,
    id: &str,
    reference: &str,
) -> Result<Reply> {
    let started = worker::Date::now().as_millis();
    let smoke = package_smoke::run(ctx, reference).await;
    let ms = worker::Date::now().as_millis().saturating_sub(started);
    let verdict = match &smoke {
        Smoke::Fine { pages } => format!("fine pages={pages}"),
        Smoke::Broken { path, .. } => format!("broken path={path}"),
        Smoke::Unchecked(why) => format!("unchecked detail={why}"),
        Smoke::Switched => "switched".to_owned(),
    };
    worker::console_log!(
        "[{}] theme.update_smoke ref={reference} {verdict} ms={ms}",
        ctx.request_id.as_str()
    );
    let (path, detail) = match smoke {
        Smoke::Broken { path, detail } => (path, detail),
        Smoke::Fine { .. } => {
            // Test builds: the binding calls this isolate made so far, for the worker test that
            // holds the update request to the subrequest budget.
            #[cfg(feature = "contract-tests")]
            worker::console_log!("package.update_calls end={}", crate::subrequests::total());
            return lazy_js::answer(ctx, p, out, 200, &[]).await;
        }
        // Said in the system log too: the owner should know the update was not tried.
        Smoke::Unchecked(why) => {
            let reply = lazy_js::answer(ctx, p, out, 200, &[]).await;
            let why = format!("the update was kept untried: {why}");
            unchecked(
                ctx,
                p,
                reference,
                "update_unchecked",
                ErrorCode::Storage,
                &why,
            )
            .await;
            return reply;
        }
        Smoke::Switched => {
            let reply = lazy_js::answer(ctx, p, out, 200, &[]).await;
            let why = "the update was not tried: the active theme changed meanwhile";
            unchecked(
                ctx,
                p,
                reference,
                "update_unchecked",
                ErrorCode::Conflict,
                why,
            )
            .await;
            return reply;
        }
    };
    // The update's own `theme.changed` line first: the log reads in the order things happened.
    lazy_js::write_logs(ctx, p, &lazy_js::field(out, "logs"), &[]).await;
    let failed = Failed {
        id,
        back: &plan.from,
        version: &plan.offer.version_text,
        reference,
        path: &path,
        detail: &detail,
        pushed: text(out, "pushed_id").zip(text(out, "pushed_version")),
    };
    revert(ctx, p, &failed).await
}

/// A theme update that failed its smoke render, and the version it replaced.
struct Failed<'a> {
    id: &'a str,
    /// The version that was active before the update, `previous` now.
    back: &'a str,
    version: &'a str,
    /// The update's reference, which the site row names while nothing else changed.
    reference: &'a str,
    path: &'a str,
    detail: &'a str,
    /// The theme (id, version) in the rollback slot before the update pushed it out: it goes back.
    pushed: Option<(String, String)>,
}

/// Makes `f.back` active again (`update_revert`: the activation moves, held to the site still
/// naming the update, so an owner's switch in between is never undone) and answers the list
/// with `reverted`. A switch back that fails is 500 `package.revert_failed`, logged.
async fn revert(ctx: &Ctx, p: &Principal, f: &Failed<'_>) -> Result<Reply> {
    let ask = Object::new();
    for (k, v) in [("id", f.id), ("from", f.back), ("failing", f.reference)] {
        set(&ask, k, &v.into());
    }
    if let Some((id, version)) = &f.pushed {
        set(&ask, "pushed_id", &id.as_str().into());
        set(&ask, "pushed_version", &version.as_str().into());
    }
    let event = p
        .event(ctx, EventKind::ThemeUpdateReverted)
        .subject(f.reference)
        .field("version", f.back)
        .field("from", f.version)
        .field("path", f.path)
        .field("detail", f.detail);
    let out = match module(ctx, &call("update_revert", &ask), None).await {
        Ok(o) if !lazy_js::field(&o, "error").is_string() => o,
        Ok(o) => {
            return Err(
                revert_failed(ctx, event, f, &text(&o, "detail").unwrap_or_default()).await,
            );
        }
        Err(e) => return Err(revert_failed(ctx, event, f, &e.to_string()).await),
    };
    if lazy_js::field(&out, "reverted").as_bool() != Some(true) {
        if lazy_js::field(&out, "kept").as_bool() == Some(true) {
            // Another switch landed meanwhile and the failing update is still in use: say so.
            let why = "the themes changed while it was tried, so nothing was switched back";
            return Err(revert_failed(ctx, event, f, why).await);
        }
        // The site names another theme now (an owner's switch): theirs stands.
        worker::console_warn!(
            "[{}] theme.update_revert_skipped ref={} path={}: the active theme changed meanwhile",
            ctx.request_id.as_str(),
            f.reference,
            f.path
        );
        let why = format!(
            "{} failed on {}, but the active theme changed meanwhile, so nothing was switched back",
            f.version, f.path
        );
        let reply = lazy_js::answer(ctx, p, &out, 200, &[]).await;
        unchecked(
            ctx,
            p,
            f.reference,
            "update_revert_skipped",
            ErrorCode::Conflict,
            &why,
        )
        .await;
        return reply;
    }
    ctx.syslog(event).await;
    let reverted = Object::new();
    let reason = format!("{}: {}", f.path, f.detail);
    for (k, v) in [
        ("version", f.back),
        ("from", f.version),
        ("reason", reason.as_str()),
    ] {
        set(&reverted, k, &v.into());
    }
    set(
        &lazy_js::field(&out, "body").unchecked_into(),
        "reverted",
        &reverted,
    );
    // Test builds, as on the passing path: the revert path is held to the same budget.
    #[cfg(feature = "contract-tests")]
    worker::console_log!("package.update_calls end={}", crate::subrequests::total());
    lazy_js::answer(ctx, p, &out, 200, &[]).await
}

/// A `theme.changed` warning (its error code makes it one) that the smoke of update
/// `reference` changed nothing: it could not conclude, or the owner switched meanwhile.
pub(super) async fn unchecked(
    ctx: &Ctx,
    p: &Principal,
    reference: &str,
    action: &str,
    code: ErrorCode,
    why: &str,
) {
    let e = p
        .event(ctx, EventKind::ThemeChanged)
        .error(code)
        .subject(reference);
    ctx.syslog(e.field("action", action).field("detail", why))
        .await;
}

/// The error when the switch back failed: the update is still active, and says so.
async fn revert_failed(
    ctx: &Ctx,
    event: plumblog_syslog::Event,
    f: &Failed<'_>,
    why: &str,
) -> Error {
    ctx.syslog(
        event
            .error(ErrorCode::PackageRevertFailed)
            .field("why", why),
    )
    .await;
    Error::new(
        ErrorCode::PackageRevertFailed,
        format!(
            "{}@{} failed to render {} ({}), and switching back to {} failed: {why}; the update \
             is still active, roll back by hand",
            f.id, f.version, f.path, f.detail, f.back
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_must_keep_the_id_and_the_offered_version() {
        let doc = r#"{"id":"a/b","version":"2.0.0","files":{}}"#;
        assert!(same_package(doc, "a/b", "2.0.0").is_ok());
        let other = same_package(doc, "a/c", "2.0.0").unwrap_err();
        assert_eq!(other.code, ErrorCode::PackageInvalid);
        let older = same_package(doc, "a/b", "2.0.1").unwrap_err();
        assert_eq!(older.code, ErrorCode::PackageInvalid);
        assert!(same_package("[]", "a/b", "2.0.0").is_err());
    }

    const THEME: PackageKind = PackageKind::Theme;

    fn raw_for(kind: PackageKind, version: &str, url: &str) -> RawOffer {
        RawOffer {
            version: version.to_owned(),
            url: url.to_owned(),
            sha256: "a".repeat(64),
            size: 10,
            api_min: plan::api(kind),
            api_max: plan::api(kind),
            min_from: None,
            changelog: String::new(),
        }
    }

    fn raw(version: &str, url: &str) -> RawOffer {
        raw_for(THEME, version, url)
    }

    #[test]
    fn a_plugin_offer_is_held_to_the_plugin_api_not_the_theme_api() {
        use plumblog_render::{API, THEME_API};
        let url = "https://a.example/b-2.0.0.zip";
        let plugin = PackageKind::Plugin;
        let ok = offer_for(
            plugin,
            "a/b",
            "1.0.0",
            Some("1.0.0"),
            &raw_for(plugin, "2.0.0", url),
        );
        assert_eq!(ok.unwrap().version_text, "2.0.0");
        // The constants differ, so an offer for the theme api only never passes as a plugin's.
        assert_ne!(API, THEME_API);
        let theme_only = raw_for(THEME, "2.0.0", url);
        let e = offer_for(plugin, "a/b", "1.0.0", Some("1.0.0"), &theme_only).unwrap_err();
        assert_eq!(e.code, ErrorCode::PackageNoUpdate);
    }

    #[test]
    fn only_a_strictly_newer_offer_for_the_version_in_place_is_taken() {
        let url = "https://a.example/b-2.0.0.zip";
        let ok = offer_for(THEME, "a/b", "1.0.0", Some("1.0.0"), &raw("2.0.0", url)).unwrap();
        assert_eq!(ok.version_text, "2.0.0");
        for (from, now, version) in [
            // The cache was written for 1.0.0, and 1.5.0 is in place now.
            ("1.0.0", Some("1.5.0"), "2.0.0"),
            ("1.0.0", None, "2.0.0"),
            // A stale or wrong cache never downgrades or reinstalls.
            ("2.0.0", Some("2.0.0"), "1.0.0"),
            ("2.0.0", Some("2.0.0"), "2.0.0"),
            ("1.0.0", Some("1.0.0"), "2.0.0-beta.1"),
        ] {
            let e = offer_for(THEME, "a/b", from, now, &raw(version, url)).unwrap_err();
            assert_eq!(
                e.code,
                ErrorCode::PackageNoUpdate,
                "{from} {now:?} {version}"
            );
        }
        for bad in ["https://127.0.0.1/z.zip", "http://a.example/z.zip"] {
            let e =
                offer_for(THEME, "a/b", "1.0.0", Some("1.0.0"), &raw("2.0.0", bad)).unwrap_err();
            assert_eq!(e.code, ErrorCode::PackageNoUpdate, "{bad}");
        }
    }

    #[test]
    fn a_failed_download_names_its_reason() {
        let e = download_error(FetchError::Url(plumblog_model::package::Reason::NotPublic));
        assert_eq!(e.code, ErrorCode::PackageDownloadFailed);
        assert_eq!(
            download_error(FetchError::TooBig).code,
            ErrorCode::PackageInvalid
        );
    }
}
