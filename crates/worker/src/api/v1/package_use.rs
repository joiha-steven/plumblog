//! A theme version switched to by hand (Use or Roll back) is tried on the site's own pages like
//! an update is, and not kept when it cannot render them (decision 2026-12-11-use-auto-revert).
//! `{default: true}` is never tried: it goes to the theme deployed with the site (the bundled one,
//! unless `blog theme push` put another there), and there is nothing to go back to.

use plumblog_model::{Error, ErrorCode, Result};
use plumblog_syslog::EventKind;
use worker::js_sys::Object;
use worker::wasm_bindgen::{JsCast, JsValue};

use super::package_smoke::{self, Smoke};
use super::package_update::{call, text, unchecked};
use super::packages::{module, set};
use crate::api::{Ctx, Principal, Reply};
use crate::lazy_js;

/// A theme version that failed its smoke render, and what it replaced.
struct Failed<'a> {
    id: &'a str,
    version: &'a str,
    /// The used version's reference, which the site row names while nothing else changed.
    reference: &'a str,
    /// What was in use before, `None` for the bundled theme.
    back: Option<(String, String)>,
    path: &'a str,
    detail: &'a str,
}

/// The reason the admin and the log show: the first page that failed and why.
fn reason(path: &str, detail: &str) -> String {
    format!("{path}: {detail}")
}

/// The answer to a theme made active as `reference` (`activate`'s `out`): `out` itself when its
/// smoke render passed or could not conclude, else the switch back ([`revert`]).
pub(super) async fn tried(
    ctx: &Ctx,
    p: &Principal,
    out: &JsValue,
    reference: &str,
) -> Result<Reply> {
    let (Some(id), Some(version)) = (text(out, "activated_id"), text(out, "activated_version"))
    else {
        return Err(Error::new(
            ErrorCode::Internal,
            "packages module: no activated id",
        ));
    };
    let smoke = package_smoke::run(ctx, reference).await;
    let (path, detail) = match smoke {
        Smoke::Broken { path, detail } => (path, detail),
        Smoke::Fine { .. } => {
            // Test builds: the binding calls this request made, for the budget test.
            #[cfg(feature = "contract-tests")]
            worker::console_log!("package.use_calls end={}", crate::subrequests::total());
            return lazy_js::answer(ctx, p, out, 200, &[]).await;
        }
        Smoke::Unchecked(why) => {
            let reply = lazy_js::answer(ctx, p, out, 200, &[]).await;
            let why = format!("the theme was kept untried: {why}");
            unchecked(ctx, p, reference, "use_unchecked", ErrorCode::Storage, &why).await;
            return reply;
        }
        Smoke::Switched => {
            let reply = lazy_js::answer(ctx, p, out, 200, &[]).await;
            let why = "the theme was not tried: the active theme changed meanwhile";
            unchecked(ctx, p, reference, "use_unchecked", ErrorCode::Conflict, why).await;
            return reply;
        }
    };
    // The activation's own `theme.changed` line first: the log reads in the order things happened.
    lazy_js::write_logs(ctx, p, &lazy_js::field(out, "logs"), &[]).await;
    let failed = Failed {
        id: &id,
        version: &version,
        reference,
        back: text(out, "from_id").zip(text(out, "from_version")),
        path: &path,
        detail: &detail,
    };
    revert(ctx, p, out, &failed).await
}

/// Puts back what the failed Use replaced (`use_revert`, held to the site still naming the used
/// theme) and answers the list with `reverted`. A failing switch back is 500
/// `package.revert_failed`, logged.
async fn revert(ctx: &Ctx, p: &Principal, used: &JsValue, f: &Failed<'_>) -> Result<Reply> {
    let ask = Object::new();
    for (k, v) in [("id", f.id), ("version", f.version), ("ref", f.reference)] {
        set(&ask, k, &v.into());
    }
    for (k, v) in [
        ("from_id", text(used, "from_id")),
        ("from_version", text(used, "from_version")),
        ("pushed_id", text(used, "pushed_id")),
        ("pushed_version", text(used, "pushed_version")),
    ] {
        if let Some(v) = v {
            set(&ask, k, &v.as_str().into());
        }
    }
    let (back_id, back_version) = f.back.clone().unwrap_or_default();
    let event = p
        .event(ctx, EventKind::ThemeUseReverted)
        .subject(f.reference)
        .field("version", f.version)
        .field("id", f.id)
        .field("back_id", &back_id)
        .field("back_version", &back_version)
        .field("path", f.path)
        .field("detail", f.detail);
    let out = match module(ctx, &call("use_revert", &ask), None).await {
        Ok(o) if !lazy_js::field(&o, "error").is_string() => o,
        Ok(o) => {
            return Err(failed(ctx, event, f, &text(&o, "detail").unwrap_or_default()).await);
        }
        Err(e) => return Err(failed(ctx, event, f, &e.to_string()).await),
    };
    if lazy_js::field(&out, "reverted").as_bool() != Some(true) {
        if lazy_js::field(&out, "kept").as_bool() == Some(true) {
            // The state changed under the Use (another switch landed first) and the failing theme is
            // still the one in use: say so plainly, the owner switches by hand.
            let why = "the themes changed while it was tried, so nothing was switched back";
            return Err(failed(ctx, event, f, why).await);
        }
        // The site names another theme now (an owner's switch): theirs stands.
        worker::console_warn!(
            "[{}] theme.use_revert_skipped ref={} path={}: the active theme changed meanwhile",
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
            "use_revert_skipped",
            ErrorCode::Conflict,
            &why,
        )
        .await;
        return reply;
    }
    ctx.syslog(event).await;
    let reverted = Object::new();
    let why = reason(f.path, f.detail);
    for (k, v) in [
        ("id", f.id),
        ("version", f.version),
        ("back_id", back_id.as_str()),
        ("back_version", back_version.as_str()),
        ("reason", why.as_str()),
    ] {
        set(&reverted, k, &v.into());
    }
    set(
        &lazy_js::field(&out, "body").unchecked_into(),
        "reverted",
        &reverted,
    );
    #[cfg(feature = "contract-tests")]
    worker::console_log!("package.use_calls end={}", crate::subrequests::total());
    lazy_js::answer(ctx, p, &out, 200, &[]).await
}

/// The error when the switch back failed: the used version is still active, and says so.
async fn failed(ctx: &Ctx, event: plumblog_syslog::Event, f: &Failed<'_>, why: &str) -> Error {
    ctx.syslog(
        event
            .error(ErrorCode::PackageRevertFailed)
            .field("why", why),
    )
    .await;
    Error::new(
        ErrorCode::PackageRevertFailed,
        format!(
            "{}@{} failed to render {} ({}), and switching back failed: {why}; it is still \
             active, switch by hand",
            f.id, f.version, f.path, f.detail
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::reason;

    #[test]
    fn the_reason_names_the_page_and_the_detail() {
        assert_eq!(reason("/", "boom"), "/: boom");
    }
}
