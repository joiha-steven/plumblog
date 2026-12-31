//! The admin updater's routes. Owner, session only and CSRF-checked before this runs (the
//! route table and `api::handle` see to it, as for every owner-only session write). The work
//! is the lazy JS module `update` (`crates/worker/js/update-*.mjs`, decision
//! 2026-12-07-update-js; [`crate::lazy_js`]): this builds its input from scratch (never the
//! request's headers), then renders the release notes with the blog's own Markdown renderer.

use plumblog_model::api::{ADMIN_UPDATES_SETTING, ANONYMITY_SETTING};
use plumblog_model::plan::Plan;
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{SettingsStore, anonymity};
use worker::js_sys::{JSON, Object, Reflect};
use worker::wasm_bindgen::{JsCast, JsValue};

use super::{Input, update_turnstile};
use crate::api::{Ctx, Principal, Reply, passkey};
use crate::cf_token;
use crate::lazy_js;

/// Where the updater keeps its R2 objects (`STATE_PREFIX` in update-plan.mjs; a test pins
/// the two). No media listing or cleanup walks the whole bucket, so these are never media.
/// The JS owns the objects; Rust only reads the lease (`plugin_deploy::lease_busy`).
pub const STATE_PREFIX: &str = "_plumblog/update/";
/// The health probe's path: its every answer carries the answering version
/// ([`crate::VERSION_HEADER`], set in `api::handle`), errors included, so the admin can tell a
/// new version that fails from an old one still answering. A test pins it to the route table.
pub const PROBE_PATH: &str = "/api/v1/update/probe";
/// How long the latest release is reused (`CACHE_MS` in update-github.mjs).
#[cfg(test)]
pub const CACHE_MINUTES: i64 = 15;
/// The key `SHA256SUMS.minisig` must verify under, as `blog update` checks it. Passed in, so
/// the JS has no second copy and only a `contract-tests` build can name another.
const RELEASE_KEY: &str = include_str!("../../../../../release/minisign.pub");

/// Test builds only: the fake GitHub and Cloudflare origin (`http://127.0.0.1:<port>`); every
/// production URL keeps its path on it.
#[cfg(feature = "contract-tests")]
const TEST_BASE_VAR: &str = "PLUMBLOG_TEST_UPDATE_BASE";
/// Test builds only: the test release key's base64 line.
#[cfg(feature = "contract-tests")]
const TEST_KEY_VAR: &str = "PLUMBLOG_TEST_RELEASE_KEY";
/// Test builds only: a short health window (ms), so a broken canary's test does not wait the
/// real three minutes.
#[cfg(feature = "contract-tests")]
const TEST_WINDOW_VAR: &str = "PLUMBLOG_TEST_HEALTH_WINDOW_MS";
/// Test builds without [`TEST_BASE_VAR`]: a closed local port, so no test ever reaches the
/// real GitHub or Cloudflare (`api.test.mjs` calls every route).
#[cfg(feature = "contract-tests")]
const TEST_NOWHERE: &str = "http://127.0.0.1:9";

/// What only a test build hands over: the fake's origin and, if set, a health window (ms).
pub(super) type TestOverrides = (String, Option<u32>);

/// The release key and, in test builds only, the overrides. A release build never reads a
/// variable, so no variable can point it elsewhere or shorten its health window.
pub(super) fn trust(var: impl Fn(&str) -> Option<String>) -> (String, Option<TestOverrides>) {
    #[cfg(feature = "contract-tests")]
    {
        let key = var(TEST_KEY_VAR).unwrap_or_else(|| RELEASE_KEY.to_owned());
        let base = var(TEST_BASE_VAR).unwrap_or_else(|| TEST_NOWHERE.to_owned());
        let window_ms = var(TEST_WINDOW_VAR).and_then(|v| v.parse().ok());
        (key, Some((base, window_ms)))
    }
    #[cfg(not(feature = "contract-tests"))]
    {
        let _ = var;
        (RELEASE_KEY.to_owned(), None)
    }
}

fn set(o: &Object, key: &str, v: &JsValue) {
    let _ = Reflect::set(o, &key.into(), v);
}

/// Subject of the daily check's failure row in the system log. Not lapped like the jobs of
/// `jobs::run`: its calls are the JS module's, which no hand count sees.
pub const UPDATE_CHECK_SUBJECT: &str = "update.daily_check";

/// The daily update check (the cron's daily run; update-cron.mjs): at most once a UTC day, it
/// asks for the newest release (counted as `via=cron`) and refreshes the cache the admin reads.
/// Last in the run and best effort: nothing here may fail the cron. A failure goes to the Worker
/// log and, when the run's hand count has `left` a call (`webhooks::SUBREQUESTS`), to the system
/// log as one `job.run` row; the JS module's own calls are not in that count, so a run that spent
/// the cap loses this check, and its row, for the day. In anonymity mode there is no automatic
/// check: nothing is asked of anyone (docs/privacy.md). Returns the calls used here: the
/// setting's read and the row (0 to 2).
pub async fn daily_check(
    env: &worker::Env,
    store: &crate::d1::D1Store,
    scope: &plumblog_syslog::Scope,
    scheduled_ms: f64,
    left: u32,
) -> u32 {
    let request_id = scope.request_id().as_str();
    if left == 0 {
        worker::console_error!("[{request_id}] update.daily_check: no call left, skipped");
        return 0;
    }
    // An unread setting skips the check: sending while the mode may be on is the worse mistake.
    match store.get_setting(ANONYMITY_SETTING).await {
        Ok(v) if anonymity::is_on(v.as_deref()) => return 1,
        Ok(_) => {}
        Err(e) => {
            worker::console_error!("[{request_id}] update.daily_check: anonymity setting: {e}");
            return 1;
        }
    }
    let left = left - 1;
    let var = |n: &str| {
        env.var(n)
            .ok()
            .map(|v| v.to_string())
            .filter(|s| !s.is_empty())
    };
    let fields = Object::new();
    set(&fields, "scheduled_ms", &scheduled_ms.into());
    let running = Object::new();
    set(&running, "version", &plumblog_model::VERSION.into());
    let (key, test) = trust(var);
    let handed = Object::new();
    set(&handed, "route", &"cron".into());
    set(&handed, "request_id", &request_id.into());
    set(&handed, "fields", &fields);
    set(&handed, "plan", &"free".into());
    set(&handed, "running", &running);
    set(&handed, "release_key", &key.into());
    set_test(&handed, test);
    let failure = match lazy_js::call(env, "update", &handed, None).await {
        Ok(out) => lazy_js::field(&out, "error").as_string().map(|e| {
            let detail = lazy_js::field(&out, "detail")
                .as_string()
                .unwrap_or_default();
            worker::console_error!("[{request_id}] update.daily_check: {e}: {detail}");
            if e == "github_unreachable" {
                ErrorCode::UpdateGithubUnreachable
            } else {
                ErrorCode::Internal
            }
        }),
        Err(e) => {
            worker::console_error!("[{request_id}] update.daily_check: {e}");
            Some(ErrorCode::Internal)
        }
    };
    match failure {
        Some(code) if left > 0 => {
            crate::jobs::record_failure(store, scope, UPDATE_CHECK_SUBJECT, code, &[]).await;
            2
        }
        Some(_) => {
            worker::console_error!("[{request_id}] update.daily_check: no call left for its entry");
            1
        }
        None => 1,
    }
}

/// Subject of the old minted tokens cleanup's rows in the system log.
pub const OLD_TOKEN_JOB: &str = "update.old_token";

/// The cron's cleanup of the narrow tokens `blog` minted before #908 (update-old-token.mjs):
/// only while `CLOUDFLARE_TOKEN` is stored next to `UPDATE_TOKEN` or `STATS_READ_TOKEN`, else
/// nothing at all (no call, no JS). One try per run; a failure waits for the next run. The JS
/// gets the calls left after the run's `used` (`fields.calls_left`) and says which outcomes are
/// new, at most that many, marking each as said before it answers (so one never marked is never
/// lost to a missing call); for each, one `job.run` row naming the `token`: its `outcome`, or the
/// failure's code and `reason`. Returns the calls counted here (the rows, 0 to 2).
pub async fn old_token(
    env: &worker::Env,
    store: &crate::d1::D1Store,
    scope: &plumblog_syslog::Scope,
    used: u32,
) -> u32 {
    if !cf_token::old_token_waits(env) {
        return 0;
    }
    let request_id = scope.request_id().as_str();
    let var = |n: &str| {
        env.var(n)
            .ok()
            .map(|v| v.to_string())
            .filter(|s| !s.is_empty())
    };
    let (key, test) = trust(var);
    let handed = Object::new();
    set(&handed, "route", &"old_token".into());
    set(&handed, "request_id", &request_id.into());
    set(&handed, "release_key", &key.into());
    let fields = Object::new();
    let left = crate::webhooks::SUBREQUESTS.saturating_sub(used);
    set(&fields, "calls_left", &left.into());
    set(&handed, "fields", &fields);
    // Its back-off ends with the version: every secret store deploys a new one.
    let running = Object::new();
    let id = crate::version_id(env).map_or(JsValue::NULL, JsValue::from);
    set(&running, "version_id", &id);
    set(&handed, "running", &running);
    set_test(&handed, test);
    let results = match lazy_js::call(env, "update", &handed, None).await {
        Ok(out) => lazy_js::field(&lazy_js::field(&out, "body"), "results"),
        Err(e) => {
            worker::console_error!("[{request_id}] update.old_token: {e}");
            return 0;
        }
    };
    if !worker::js_sys::Array::is_array(&results) {
        worker::console_error!("[{request_id}] update.old_token: no results from the module");
        return 0;
    }
    let mut rows = 0;
    for r in worker::js_sys::Array::from(&results).iter() {
        let get = |k: &str| lazy_js::field(&r, k).as_string().unwrap_or_default();
        if lazy_js::field(&r, "report").as_bool() != Some(true) {
            continue;
        }
        if used + rows >= crate::webhooks::SUBREQUESTS {
            worker::console_error!("[{request_id}] update.old_token: no call left for its entry");
            break;
        }
        let at = u64::try_from(crate::jobs::now_ms()).unwrap_or_default();
        let event = scope
            .event(plumblog_syslog::EventKind::ScheduledJob, at)
            .subject(OLD_TOKEN_JOB)
            .field("old", &get("token"));
        let event = if get("outcome") == "failed" {
            let code = ErrorCode::parse(&format!("update.{}", get("error")))
                .unwrap_or(ErrorCode::UpdateCloudflareError);
            event.error(code).field("reason", &get("reason"))
        } else {
            event.field("outcome", &get("outcome"))
        };
        plumblog_syslog::record(store, event, |m| worker::console_error!("{m}")).await;
        rows += 1;
    }
    rows
}

pub(super) fn set_test(handed: &Object, test: Option<TestOverrides>) {
    if let Some((base, window_ms)) = test {
        let t = Object::new();
        set(&t, "base", &base.into());
        if let Some(ms) = window_ms {
            set(&t, "health_window_ms", &ms.into());
        }
        set(handed, "test", &t);
    }
}

/// The owner's switch "Allow updates from the admin" ([`ADMIN_UPDATES_SETTING`]): off unless
/// set to `true`. Every route that writes to Cloudflare checks it before any lease or call.
pub(crate) async fn admin_updates_on(ctx: &Ctx) -> Result<bool> {
    Ok(ctx
        .store
        .get_setting(ADMIN_UPDATES_SETTING)
        .await?
        .is_some_and(|v| v == "true"))
}

/// The refusal while [`admin_updates_on`] is false.
pub(super) fn admin_disabled() -> Error {
    Error::new(
        ErrorCode::UpdateAdminDisabled,
        "updates from the admin are switched off",
    )
}

/// `GET /api/v1/update`, `PUT /api/v1/update/token`, `POST /api/v1/update/token/view`,
/// `POST /api/v1/update/turnstile`, `POST /api/v1/update/run` and `POST /api/v1/update/probe`.
///
/// # Errors
/// The module's refusal as its `update.*` code (detail logged, never answered), or
/// `internal` when the module cannot be reached.
pub async fn handle(ctx: &Ctx, p: &Principal, route: &str, input: &Input) -> Result<Reply> {
    let allowed = admin_updates_on(ctx).await?;
    if !allowed && starts_something(route, input) {
        return Err(admin_disabled());
    }
    if let Some(what) = proof_for(route) {
        passkey::reauthenticate(ctx, p.session_user()?, &input.proof(), what).await?;
    }
    let host = update_turnstile::host(ctx, route).await?;
    let turnstile = match route {
        "turnstile" => Some(update_turnstile::Before::read(ctx).await?),
        _ => None,
    };
    // Anonymity mode: the module asks nothing by itself, only on the owner's "Check now".
    let anonymous = ctx.store.get_setting(ANONYMITY_SETTING).await?;
    let anonymous = anonymity::is_on(anonymous.as_deref());
    let var = |n: &str| {
        ctx.env
            .var(n)
            .ok()
            .map(|v| v.to_string())
            .filter(|s| !s.is_empty())
    };
    // What the module is told, built from scratch: the route, its checked fields, the plan,
    // what runs and the release key (`test` only in test builds). Nothing from the headers.
    let names: &[&str] = match route {
        "status" => &["refresh"],
        "token" => &["token", "remember"],
        "token_view" => &[],
        "turnstile" => &["replace"],
        // The probe's version is `running.version_id`: this Worker's own CF_VERSION_METADATA,
        // never a field the browser sends.
        "probe" => &["nonce"],
        // `seen`: what the admin's probe got back ({status, version}); trusted only to fail.
        _ => &["action", "version", "token", "seen"],
    };
    let fields = Object::new();
    for name in names {
        if let Some(v) = input.json(name).and_then(|j| JSON::parse(&j).ok()) {
            set(&fields, name, &v);
        }
    }
    let running = Object::new();
    set(&running, "version", &plumblog_model::VERSION.into());
    let id = crate::version_id(&ctx.env).map_or(JsValue::NULL, JsValue::from);
    set(&running, "version_id", &id);
    let plan = if ctx.plan().await == Plan::Free {
        "free"
    } else {
        "paid"
    };
    let (key, test) = trust(var);
    let handed = Object::new();
    set(&handed, "route", &route.into());
    set(&handed, "request_id", &ctx.request_id.as_str().into());
    set(&handed, "fields", &fields);
    set(&handed, "plan", &plan.into());
    set(&handed, "running", &running);
    set(&handed, "release_key", &key.into());
    if anonymous {
        set(&handed, "anonymous", &true.into());
    }
    if route == "token_view" {
        set(&handed, "needed", &needed());
    }
    if !host.is_empty() {
        set(&handed, "host", &host.into());
    }
    if let Some(t) = &turnstile {
        t.hand(&handed);
    }
    set_test(&handed, test);
    let out = lazy_js::call(&ctx.env, "update", &handed, None)
        .await
        .map_err(|e| Error::new(ErrorCode::Internal, format!("update module: {e}")))?;
    if let Some(md) = lazy_js::field(&out, "notes").as_string() {
        let latest =
            Reflect::get(&lazy_js::field(&out, "body"), &"latest".into()).unwrap_or(JsValue::NULL);
        let html = plumblog_markdown::render(&md, plumblog_markdown::Options::default()).html;
        if latest.is_object() {
            set(latest.unchecked_ref(), "notes_html", &html.into());
        }
    }
    let secrets: Vec<String> = input
        .str("token")
        .map(|t| t.trim().to_owned())
        .into_iter()
        .chain(cf_token::held(&ctx.env))
        .filter(|t| !t.is_empty())
        .collect();
    if let Some(t) = turnstile {
        return t.finish(ctx, p, &out, secrets).await;
    }
    if route == "status" {
        let body = lazy_js::field(&out, "body");
        if body.is_object() {
            set(body.unchecked_ref(), "admin_updates", &allowed.into());
            set(body.unchecked_ref(), "manual_check", &anonymous.into());
        }
    }
    lazy_js::answer(ctx, p, &out, 200, &secrets).await
}

/// `cloudflare::ONE_TOKEN_GROUPS` as `[{group, required, probe_method, probe_path, probe_body,
/// used_when}]`, for the token view's probes and lights: the module has no copy of its own.
fn needed() -> JsValue {
    let list = worker::js_sys::Array::new();
    for g in plumblog_model::cloudflare::ONE_TOKEN_GROUPS {
        let o = Object::new();
        set(&o, "group", &g.group.into());
        set(&o, "required", &g.required.into());
        let (method, path, body) = g.probe;
        set(&o, "probe_method", &method.into());
        set(&o, "probe_path", &path.into());
        if let Some(b) = body {
            set(&o, "probe_body", &b.into());
        }
        set(&o, "used_when", &g.used.name().into());
        list.push(&o);
    }
    list.into()
}

/// Storing, forgetting or looking at the stored token: a stolen session cookie alone must not
/// swap the blog's Cloudflare token or read what it may do. Nor may it turn the bot check on,
/// which gives an address 20 wrong passwords instead of 5. The same proof as adding a passkey,
/// named for the log.
fn proof_for(route: &str) -> Option<&'static str> {
    match route {
        "token" | "token_view" => Some("update token"),
        "turnstile" => Some("bot check"),
        _ => None,
    }
}

/// What the owner's switch "Allow updates from the admin" holds back: a new run, storing the
/// Cloudflare token, and setting up the bot check. Looking at the status, the health probe of a
/// run that already started, and every way out of a run (next, cancel, roll back, dismiss,
/// abandon) or out of a stored token (`remember: false`) stay open, so turning the switch off never strands a run.
fn starts_something(route: &str, input: &Input) -> bool {
    match route {
        "run" => input.str("action") == Some("start"),
        "token" => input.json("remember").as_deref() == Some("true"),
        "turnstile" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The JS twin names the same prefix and cache time.
    #[test]
    fn constants_match_the_js() {
        let plan = include_str!("../../../js/update-plan.mjs");
        assert!(plan.contains(&format!("STATE_PREFIX = \"{STATE_PREFIX}\"")));
        let github = include_str!("../../../js/update-github.mjs");
        assert!(github.contains(&format!("CACHE_MS = {CACHE_MINUTES} * 60 * 1000")));
        // The health proof is an internal setting: never answered, never writable by the API.
        let live = include_str!("../../../js/update-steps-live.mjs");
        let key = plumblog_store::UPDATE_PROBE_KEY;
        assert!(live.contains(&format!("PROBE_KEY = \"{key}\"")));
        assert!(plumblog_store::is_internal_setting(key));
        let deploy = include_str!("../../../js/update-steps-deploy.mjs");
        let probe = plumblog_model::api::ROUTES
            .iter()
            .find(|r| r.id == plumblog_model::api::RouteId::UpdateProbe)
            .map(|r| r.path);
        assert!(probe.is_some_and(|p| deploy.contains(&format!("PROBE_PATH = \"{p}\""))));
        assert_eq!(probe, Some(PROBE_PATH));
        for other in [
            plumblog_model::api::MEDIA_CLEAN_PREFIX,
            plumblog_model::PLUGIN_ON_PREFIX,
        ] {
            assert!(!STATE_PREFIX.starts_with(other) && !other.starts_with(STATE_PREFIX));
        }
    }

    /// A release build reads no variable: the test origin and key cannot exist in it.
    #[cfg(not(feature = "contract-tests"))]
    #[test]
    fn release_builds_ignore_override_variables() {
        let var = |_: &str| -> Option<String> { panic!("a release build read a variable") };
        assert_eq!(trust(var), (RELEASE_KEY.to_owned(), None));
    }

    /// Every route that asks for proof takes exactly the fields the passkey routes check.
    #[test]
    fn proof_routes_take_the_reauth_fields() {
        use plumblog_model::api::{ROUTES, RouteId};
        for id in [
            RouteId::UpdateToken,
            RouteId::UpdateTokenView,
            RouteId::UpdateTurnstile,
            RouteId::UserRole,
            RouteId::UserDisabled,
            RouteId::UserDelete,
            RouteId::InviteCreate,
            RouteId::SettingPut,
        ] {
            let r = ROUTES.iter().find(|r| r.id == id);
            let names: Vec<&str> = r
                .map(|r| r.fields.iter().map(|f| f.name).collect())
                .unwrap_or_default();
            for n in passkey::REAUTH_FIELDS {
                assert!(names.contains(n), "{id:?}: {n}");
            }
        }
    }

    #[test]
    fn the_built_in_key_is_a_minisign_key() {
        let line = RELEASE_KEY.lines().nth(1).unwrap_or(RELEASE_KEY).trim();
        assert_eq!(line.len(), 56, "{RELEASE_KEY}");
    }
}
