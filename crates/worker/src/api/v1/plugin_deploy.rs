//! `deploy_jobs`: the one assembler of the plugin Worker `<name>-jobs` (decision
//! `2026-12-13-plugin-worker`, part A; `docs/architecture/plugin-server.md`). This side picks
//! the server parts that are switched on (bundled plugins and installed packages) and reads
//! their `server/` files; the lazy JS module `jobs` (`crates/worker/js/jobs-api.mjs`,
//! `update-jobs*.mjs`) does the Cloudflare work with the owner's token, under the updater's
//! lease. The token is the one-click updater's: pasted, else (an admin session only) the
//! remembered one (`cf_token::remembered`); it is never logged, and every error text is scrubbed of it
//! here a second time.

use plumblog_model::package_store::PackageRef;
use plumblog_model::plugin_server::SERVER_DIR;
use plumblog_model::{Error, ErrorCode, Permission};
use plumblog_render::Plugin;
use plumblog_store::{SettingsStore, SiteStore};
use serde_json::Value;
use worker::Env;
use worker::js_sys::{JSON, Object, Reflect};
use worker::wasm_bindgen::JsValue;

use super::Input;
use crate::api::{Ctx, Principal, Reply};
use crate::cf_token::{self, scrub};
use crate::d1::D1Store;
use crate::lazy_js;
use crate::pages::source;

/// The runtime as the repo has it (`plugin-worker/modules.mjs` uploads it as `runtime.mjs`).
const RUNTIME_SOURCE: &str = include_str!("../../../../../plugin-worker/runtime.mjs");
/// Where a test build makes `deploy_jobs` fail before any Cloudflare call.
pub const FAIL_POINT: &str = "plugin:deploy_jobs";
/// Where a test build holds a deploy once it has the lease, before its reads.
#[cfg(feature = "contract-tests")]
const LEASED_POINT: &str = "plugin:deploy_jobs:leased";
/// The skip reason of an installed plugin whose document read but did not load.
const UNLOADABLE: &str = "plugin.load_failed";
/// The plugin Worker's service binding on the blog Worker.
const PLUGIN_WORKER_BINDING: &str = "JOBS";
/// The only codes a deploy fails with: the updater's, so the admin says the same words.
const CODES: &[ErrorCode] = &[
    ErrorCode::UpdateTokenMissing,
    ErrorCode::UpdateTokenInvalid,
    ErrorCode::UpdateTokenRejected,
    ErrorCode::UpdateAccountMismatch,
    ErrorCode::UpdateRunBusy,
    ErrorCode::UpdateNeedsDeploy,
    ErrorCode::UpdateCloudflareError,
    // A failure after a Cloudflare write: something changed, so never "nothing changed".
    ErrorCode::UpdatePartial,
];

/// A server part uploaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeployedPart {
    pub name: String,
    pub version: String,
}

/// A switched-on server part left out, and why (a code: `plugin.server_api`, the
/// `[server]` table unusable, the plugin not loading (`plugin.load_failed`), or a
/// `plugin.bundle_*` code of `plugin-worker/modules.mjs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

/// What a deploy uploaded. `created`: the blog had no `JOBS` binding and now has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobsDeployed {
    pub parts: Vec<DeployedPart>,
    pub skipped: Vec<Skipped>,
    pub created: bool,
}

/// Whether `deploy_jobs` can run without asking the owner for anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// No remembered token: the owner must paste one.
    NeedsToken,
    /// A token, but this blog has no `JOBS` yet: the deploy creates `<name>-jobs` first.
    NoJobsYet,
}

/// A refused or failed deploy: one of [`CODES`], with a detail for the log (token-free).
/// `done`: for `update.partial`, the step ids that ran (`d1_created`, `uninstalled:<name>`...).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobsError {
    pub code: ErrorCode,
    pub detail: String,
    pub done: Vec<String>,
}

impl From<JobsError> for Error {
    fn from(e: JobsError) -> Self {
        let out = Error::new(e.code, format!("{}: {}", e.code.as_str(), e.detail));
        if e.code != ErrorCode::UpdatePartial {
            return out;
        }
        // The client is told what changed, so it never says "nothing changed" for a partial.
        out.with_extra("done", Value::from(e.done).to_string())
    }
}

/// The most step ids a partial answer carries: one per write, uninstalls included.
const MAX_DONE: usize = 256;

/// The `done` list of a module's partial answer (`extra.done`), keeping only step ids: short,
/// of `[A-Za-z0-9_:.-]`, holding none of `secrets`.
fn done_from(v: &Value, secrets: &[String]) -> Vec<String> {
    let id = |s: &&str| {
        let shaped = (1..=128).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_:.-".contains(&b));
        shaped && !secrets.iter().any(|t| s.contains(t.as_str()))
    };
    let list = v.as_array().map_or(&[][..], Vec::as_slice);
    list.iter()
        .filter_map(Value::as_str)
        .filter(id)
        .take(MAX_DONE)
        .map(str::to_owned)
        .collect()
}

/// A server part ready for the upload, as `plugin-worker/modules.mjs` takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerPart {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub hosts: Vec<String>,
    /// `(path, text)`, every file under `server/`.
    pub files: Vec<(String, String)>,
}

/// Server parts, and those left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    pub ready: Vec<ServerPart>,
    pub skipped: Vec<Skipped>,
}

impl Parts {
    /// Adds `plugin`'s server part (`files` its `server/` files); a plugin without a
    /// `[server]` table adds nothing.
    fn add(&mut self, plugin: &Plugin, files: Vec<(String, String)>) {
        let Some(declared) = plugin.declared_server() else {
            return;
        };
        let name = plugin.name().to_owned();
        let Some(server) = plugin.server() else {
            let reason = if declared.speaks().is_none() {
                "plugin.server_api"
            } else {
                "plugin.server_unusable"
            };
            let reason = reason.to_owned();
            self.skipped.push(Skipped { name, reason });
            return;
        };
        self.ready.push(ServerPart {
            name,
            version: plugin.version().to_owned(),
            entry: server.entry.clone(),
            hosts: server.hosts.clone(),
            files: files
                .into_iter()
                .filter(|(p, _)| p.starts_with(SERVER_DIR))
                .collect(),
        });
    }

    /// Each installed plugin that did not load, left out with [`UNLOADABLE`] so the owner
    /// sees it; it stays known, so it keeps its tables.
    fn unloadable(&mut self, unloaded: &[crate::plugin_package::Unloaded]) {
        for u in unloaded {
            self.skipped.push(Skipped {
                name: u.name.clone(),
                reason: UNLOADABLE.to_owned(),
            });
        }
    }

    /// Only the parts whose plugin `on` says is switched on.
    fn only(mut self, on: impl Fn(&str) -> bool) -> Self {
        self.ready.retain(|p| on(&p.name));
        self.skipped.retain(|s| on(&s.name));
        self
    }
}

/// The server parts of the bundled plugins (`plugins/<name>/`), switched on or not.
#[must_use]
pub fn bundled_parts() -> Parts {
    let mut parts = Parts::default();
    for (name, files) in source::PLUGIN_FILES {
        // A bundled plugin that does not load is logged by the theme runtime; no part here.
        let Ok(plugin) = Plugin::load(name, files, &crate::pages::plugin_assets_url(name)) else {
            continue;
        };
        let texts = files
            .iter()
            .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
            .collect();
        parts.add(&plugin, texts);
    }
    parts
}

fn has_jobs(env: &Env) -> bool {
    let env: &JsValue = env.as_ref();
    Reflect::get(env, &PLUGIN_WORKER_BINDING.into())
        .is_ok_and(|v| !v.is_undefined() && !v.is_null())
}

/// Whether a deploy can run as it is: a remembered token, and a `JOBS` binding.
#[must_use]
pub fn can_deploy(env: &Env) -> Readiness {
    match (cf_token::remembered(env), has_jobs(env)) {
        (None, _) => Readiness::NeedsToken,
        (Some(_), false) => Readiness::NoJobsYet,
        (Some(_), true) => Readiness::Ready,
    }
}

/// The module's error code as one of [`CODES`]: anything else (a bug, a refusal the deploy does
/// not name, such as `update.rollback_first`) is a Cloudflare error with its detail.
fn code_of(raw: &str) -> ErrorCode {
    ErrorCode::parse(raw)
        .filter(|c| CODES.contains(c))
        .unwrap_or(ErrorCode::UpdateCloudflareError)
}

fn fail(code: ErrorCode, detail: &str, secrets: &[String]) -> JobsError {
    let detail = scrub(detail, secrets);
    worker::console_error!(
        "plugin.jobs_deploy_failed code={} detail={detail}",
        code.as_str()
    );
    JobsError {
        code,
        detail,
        done: Vec::new(),
    }
}

/// A holder id for the updater's lease and the test hooks: this deploy alone.
fn holder() -> String {
    // The bits of a random float: unique enough beside the time, with no lossy cast.
    let n = worker::js_sys::Math::random().to_bits();
    format!("jobs-{}-{n:x}", worker::Date::now().as_millis())
}

/// The plugin name of an installed package id (`<author>/<name>`): the part after the slash.
fn package_name(id: &str) -> &str {
    id.rsplit_once('/').map_or(id, |(_, n)| n)
}

/// Every plugin whose package is still here, switched on or off: each bundled plugin and each
/// installed plugin package (any version). Only a part outside this list gets `uninstall`
/// (switching off keeps the data; removing the package drops it). A failed read refuses.
async fn known(store: &D1Store) -> Result<Vec<String>, String> {
    let rows = store
        .installed_packages()
        .await
        .map_err(|e| format!("installed packages: {e}"))?;
    known_from(&rows)
}

/// [`known`] from the rows read. A list as long as the read's cap refuses.
fn known_from(
    rows: &[(
        plumblog_model::package_store::PackageKind,
        crate::d1::ThemeRow,
    )],
) -> Result<Vec<String>, String> {
    // A cut-short list would make a kept package look removed, and removal drops its tables.
    if rows.len() >= crate::d1::INSTALLED_MAX {
        return Err(format!(
            "installed packages: {} rows, the list may be cut short",
            rows.len()
        ));
    }
    let installed = rows
        .iter()
        .filter(|(k, _)| *k == plumblog_model::package_store::PackageKind::Plugin)
        .map(|(_, (id, ..))| package_name(id).to_owned());
    let mut names: Vec<String> = source::PLUGIN_FILES
        .iter()
        .map(|(n, _)| (*n).to_owned())
        .chain(installed)
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// The switched-on server parts, bundled and installed, plus `carry`'s part though it is off:
/// a removal uploads it once more so its `uninstall` hook runs (decision
/// 2026-12-15-plugin-remove-runs-uninstall). An installed plugin whose document did not read (an
/// R2 error) refuses the deploy: an upload without it would drop its part.
async fn switched_on(
    env: &Env,
    store: &D1Store,
    carry: Option<&PackageRef>,
) -> Result<Parts, String> {
    let states = store
        .list_plugins()
        .await
        .map_err(|e| format!("plugins: {e}"))?;
    let carried = carry.map(|r| r.id.name.as_str());
    let on = |name: &str| states.iter().any(|s| s.id == name && s.enabled) || carried == Some(name);
    let mut parts = bundled_parts();
    let head = store.site_head().await.map_err(|e| format!("site: {e}"))?;
    // Last, so it never pushes an active plugin past the reader's cap; a plugin switched off by
    // its row is in the active set already (the second entry by that name is skipped).
    let listed = [head.plugin_packages, carry.map(PackageRef::value)];
    let listed = listed.into_iter().flatten().collect::<Vec<_>>().join(",");
    let head = (!listed.is_empty()).then_some(listed);
    let read = |r: plumblog_model::package_store::PackageRef| -> std::pin::Pin<Box<dyn Future<Output = _>>> {
        let env = env.clone();
        Box::pin(async move { crate::theme_package::fetch(&env, &r).await })
    };
    let set = crate::plugin_package::read(head.as_deref(), &read, true).await;
    if set.incomplete {
        return Err("an installed plugin's document did not read; nothing deployed".to_owned());
    }
    let (loaded, unloaded) = set.plugins_with_files(SERVER_DIR);
    for (plugin, files) in loaded {
        parts.add(&plugin, files);
    }
    for u in &unloaded {
        worker::console_error!(
            "plugin.package_unloadable package={} detail={}; its part is left out and keeps \
             its tables",
            u.package,
            u.detail
        );
    }
    parts.unloadable(&unloaded);
    Ok(parts.only(on))
}

fn set(o: &Object, key: &str, v: &JsValue) {
    let _ = Reflect::set(o, &key.into(), v);
}

/// The module's input: the lease holder, the pasted token (if any), the parts, the plugins
/// still present (`known`), the runtime, what the uninstall envelope says of the site and, in
/// test builds, the fake's origin.
fn handed(
    holder: &str,
    pasted: Option<&str>,
    (parts, known): (&[ServerPart], &[String]),
    site: (&str, &str),
) -> Object {
    let list: Vec<Value> = parts.iter().map(part_json).collect();
    let parts = JSON::parse(&Value::Array(list).to_string()).unwrap_or(JsValue::NULL);
    let known = JSON::parse(&serde_json::json!(known).to_string()).unwrap_or(JsValue::NULL);
    let fields = Object::new();
    if let Some(t) = pasted {
        set(&fields, "token", &t.into());
    }
    let s = Object::new();
    set(&s, "url", &site.0.into());
    set(&s, "lang", &site.1.into());
    let o = Object::new();
    set(&o, "request_id", &holder.into());
    set(&o, "fields", &fields);
    set(&o, "parts", &parts);
    set(&o, "known", &known);
    set(&o, "runtime", &RUNTIME_SOURCE.into());
    set(&o, "site", &s);
    o
}

fn part_json(p: &ServerPart) -> Value {
    let files: Vec<Value> = p
        .files
        .iter()
        .map(|(path, content)| serde_json::json!({"path": path, "content": content}))
        .collect();
    serde_json::json!({
        "name": p.name, "version": p.version, "entry": p.entry, "hosts": p.hosts, "files": files,
    })
}

/// The module's `body` as [`JobsDeployed`], with the parts this side already left out.
fn deployed(body: &Value, mut skipped: Vec<Skipped>) -> Option<JobsDeployed> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let parts = body
        .get("parts")?
        .as_array()?
        .iter()
        .map(|p| {
            Some(DeployedPart {
                name: s(p, "name")?,
                version: s(p, "version")?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    for p in body
        .get("skipped")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        skipped.push(Skipped {
            name: s(p, "name")?,
            reason: s(p, "reason")?,
        });
    }
    let created = body.get("created")?.as_bool()?;
    Some(JobsDeployed {
        parts,
        skipped,
        created,
    })
}

/// How a call into the module `jobs` failed: `Call` when it never answered (module load,
/// isolate), so it could not have dropped a lease it was handed; `Answer` when it answered
/// with an `error` (its `deployJobs` drops the lease itself).
enum Failed {
    Call(JobsError),
    Answer(JobsError),
}

impl From<Failed> for JobsError {
    fn from(f: Failed) -> Self {
        match f {
            Failed::Call(e) | Failed::Answer(e) => e,
        }
    }
}

/// One call into the module `jobs`: its `body`, or its `error` as one of [`CODES`].
async fn call_jobs(env: &Env, input: &Object, secrets: &[String]) -> Result<JsValue, JobsError> {
    Ok(try_jobs(env, input, secrets).await?)
}

/// [`call_jobs`], telling a call that never answered from an answered `error`.
async fn try_jobs(env: &Env, input: &Object, secrets: &[String]) -> Result<JsValue, Failed> {
    let code = ErrorCode::UpdateCloudflareError;
    let out = lazy_js::call(env, "jobs", input, None)
        .await
        .map_err(|e| Failed::Call(fail(code, &format!("jobs module: {e}"), secrets)))?;
    deploy_lines(env, input, &out).await;
    if let Some(raw) = lazy_js::field(&out, "error").as_string() {
        let detail = lazy_js::field(&out, "detail")
            .as_string()
            .unwrap_or_default();
        let mut e = fail(code_of(&raw), &format!("{raw}: {detail}"), secrets);
        if e.code == ErrorCode::UpdatePartial {
            let done = lazy_js::field(&lazy_js::field(&out, "extra"), "done");
            let done = JSON::stringify(&done)
                .ok()
                .and_then(|s| s.as_string())
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .unwrap_or(Value::Null);
            e.done = done_from(&done, secrets);
        }
        return Err(Failed::Answer(e));
    }
    Ok(lazy_js::field(&out, "body"))
}

/// Writes the lines leaving parts logged during `uninstall` (the answer's `logs`, a deploy's
/// only, kept on a failed deploy too) to the System log, under the deploy's request id.
async fn deploy_lines(env: &Env, input: &Object, out: &JsValue) {
    let lines = lazy_js::field(out, "logs");
    if lines.is_undefined() || lines.is_null() {
        return;
    }
    let lines = JSON::stringify(&lines)
        .ok()
        .and_then(|s| s.as_string())
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    if lines.as_array().is_none_or(Vec::is_empty) {
        return;
    }
    let holder = lazy_js::field(input, "request_id")
        .as_string()
        .unwrap_or_default();
    let id = plumblog_model::RequestId::parse(&holder)
        .unwrap_or_else(plumblog_model::RequestId::unknown);
    match env.d1("DB") {
        Ok(db) => {
            let scope = plumblog_syslog::Scope::new(id, None);
            let known = lazy_js::field(input, "known");
            let known: Vec<String> = JSON::stringify(&known)
                .ok()
                .and_then(|s| s.as_string())
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            crate::plugin_events::deploy_lines(&D1Store::new(db), &scope, &lines, &known).await;
        }
        Err(e) => worker::console_error!("[{holder}] plugin.deploy_lines: DB: {e}"),
    }
}

/// The deploy call's outcome, after `give_back` ran when the call never answered: else the
/// lease would block the updater (`run_busy`) until it expires.
async fn released<T>(
    out: Result<T, Failed>,
    give_back: impl Future<Output = ()>,
) -> Result<T, JobsError> {
    match out {
        Err(Failed::Call(e)) => {
            give_back.await;
            Err(e)
        }
        other => Ok(other?),
    }
}

/// The updater's lease for this deploy (its etag): `update.run_busy` while another holds it.
async fn take_lease(env: &Env, holder: &str, secrets: &[String]) -> Result<String, JobsError> {
    let o = Object::new();
    set(&o, "op", &"lease".into());
    set(&o, "request_id", &holder.into());
    let body = call_jobs(env, &o, secrets).await?;
    lazy_js::field(&body, "lease")
        .as_string()
        .filter(|l| !l.is_empty())
        .ok_or_else(|| {
            let code = ErrorCode::UpdateCloudflareError;
            fail(code, "jobs module: a lease without its etag", secrets)
        })
}

/// Gives the lease back after a failed read or a deploy call that never answered; a failure is logged by [`fail`] and the lease
/// expires on its own.
async fn give_back(env: &Env, lease: &str, secrets: &[String]) {
    let o = Object::new();
    set(&o, "op", &"drop".into());
    set(&o, "lease", &lease.into());
    // Logged by `fail` inside; the caller reports the read's error, not this one.
    let _logged = call_jobs(env, &o, secrets).await;
}

/// What the deploy reads under the lease: the switched-on parts, the plugins still present,
/// whether anonymity mode is on, and the site's `(origin, lang)` for the uninstall envelope.
type Read = (Parts, Vec<String>, bool, (String, String));

/// Reads [`Read`].
async fn read_under_lease(env: &Env, carry: Option<&PackageRef>) -> Result<Read, String> {
    let db = env.d1("DB").map_err(|e| format!("DB: {e}"))?;
    let store = D1Store::new(db);
    let parts = switched_on(env, &store, carry).await?;
    let known = known(&store).await?;
    // An unread setting fails the deploy: leaving the new Worker's logs on is the worse mistake.
    let anonymous = store
        .get_setting(plumblog_model::api::ANONYMITY_SETTING)
        .await
        .map_err(|e| format!("anonymity setting: {e}"))?;
    let anonymous = plumblog_store::anonymity::is_on(anonymous.as_deref());
    let site = crate::pages::settings(&store)
        .await
        .map_err(|e| format!("settings: {e}"))?;
    Ok((
        parts,
        known,
        anonymous,
        (site.origin.unwrap_or_default(), site.lang),
    ))
}

/// Whether the remembered token may stand in for a pasted one: never for an API token, so a
/// leaked owner token cannot upload its own code with the owner's Cloudflare token; an admin
/// session may (its caller already passed the owner's `admin_updates` switch), and so may the
/// scheduled run, which installs only a patch from the pinned author key with nothing new to
/// accept (decision 2026-12-15-scheduled-plugin-updates).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remembered {
    Allowed,
    Refused,
}

impl Remembered {
    /// The rule for `p`: only a session or the scheduled run may fall back to the remembered token.
    #[must_use]
    pub fn for_principal(p: &Principal) -> Self {
        if matches!(p, Principal::Session { .. } | Principal::Auto) {
            Self::Allowed
        } else {
            Self::Refused
        }
    }
}

/// Whether a deploy or an update holds the updater's lease at `now` (`update-state.mjs`
/// `takeLease`). A switch that redeploys asks before it writes its flag: written meanwhile, the
/// flag could be read by that deploy (which then carries the part) and undone after this
/// request's own deploy is turned away, so the data would say off while the Worker carries it.
///
/// # Errors
/// `update.cloudflare_error` when the lease cannot be read.
pub async fn lease_busy(env: &Env, now: i64) -> plumblog_model::Result<bool> {
    let key = format!("{}lease.json", super::update::STATE_PREFIX);
    let unread = |e: String| {
        Error::new(
            ErrorCode::UpdateCloudflareError,
            format!("the updater's lease did not read: {e}"),
        )
    };
    let obj = env
        .bucket("MEDIA")
        .map_err(|e| unread(e.to_string()))?
        .get(&key)
        .execute()
        .await
        .map_err(|e| unread(e.to_string()))?;
    let Some(body) = obj.as_ref().and_then(worker::Object::body) else {
        return Ok(false);
    };
    let text = body.text().await.map_err(|e| unread(e.to_string()))?;
    let until = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("expires_at").and_then(Value::as_f64));
    #[expect(clippy::cast_precision_loss, reason = "ms since 1970, exact in an f64")]
    Ok(until.is_some_and(|t| t > now as f64))
}

/// Uploads `<name>-jobs` with every switched-on server part, creating it, its D1 and the
/// blog's `JOBS` binding when the blog has none. `token`: one the owner pasted now; else the
/// remembered one, when `remembered` allows it. `carry`: a plugin package being removed whose
/// part goes in though it is off (only `remove_plugin` passes one). Order and what a failure
/// leaves: `docs/architecture/plugin-server.md`.
///
/// # Errors
/// One of [`CODES`]; the detail is for the log and never holds the token.
pub async fn deploy_jobs(
    env: &Env,
    token: Option<&str>,
    remembered: Remembered,
    carry: Option<&PackageRef>,
) -> Result<JobsDeployed, JobsError> {
    let pasted = token.map(str::trim).filter(|t| !t.is_empty());
    let stored = match remembered {
        Remembered::Allowed => cf_token::remembered(env),
        Remembered::Refused => None,
    };
    let secrets: Vec<String> = pasted
        .map(str::to_owned)
        .into_iter()
        .chain(stored)
        .collect();
    if secrets.is_empty() {
        let why = match remembered {
            Remembered::Allowed => "no pasted or remembered token",
            Remembered::Refused => "an API token must paste its own Cloudflare token",
        };
        return Err(fail(ErrorCode::UpdateTokenMissing, why, &[]));
    }
    let holder = holder();
    let code = ErrorCode::UpdateCloudflareError;
    crate::test_hooks::fail_at_env(env, &holder, FAIL_POINT, code)
        .await
        .map_err(|e| fail(e.code, &e.detail, &secrets))?;
    // The lease comes before the reads: a list read earlier could miss a plugin installed
    // (and deployed under the lease) since, and its tables would be dropped as gone.
    let lease = take_lease(env, &holder, &secrets).await?;
    // Test builds: a worker-test installs a plugin here, which the reads below must see.
    #[cfg(feature = "contract-tests")]
    crate::test_hooks::pause_env(env, &holder, LEASED_POINT).await;
    let (parts, known, anonymous, (url, lang)) = match read_under_lease(env, carry).await {
        Ok(read) => read,
        Err(e) => {
            give_back(env, &lease, &secrets).await;
            return Err(fail(code, &e, &secrets));
        }
    };
    // What the deploy takes as still present: a plugin missing here gets `uninstall`.
    worker::console_log!("plugin.jobs_read known={}", known.join(","));
    // The token the module uses is the one chosen here (pasted, else the remembered one when
    // allowed): the module never reads the secret itself.
    let chosen = secrets.first().map(String::as_str);
    let input = handed(&holder, chosen, (&parts.ready, &known), (&url, &lang));
    set(&input, "op", &"deploy".into());
    set(&input, "lease", &lease.as_str().into());
    set(&input, "anonymous", &anonymous.into());
    let var = |n: &str| {
        env.var(n)
            .ok()
            .map(|v| v.to_string())
            .filter(|s| !s.is_empty())
    };
    super::update::set_test(&input, super::update::trust(var).1);
    let out = try_jobs(env, &input, &secrets).await;
    let out = released(out, give_back(env, &lease, &secrets)).await?;
    let body = JSON::stringify(&out)
        .ok()
        .and_then(|s| s.as_string())
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    let done = deployed(&body, parts.skipped)
        .ok_or_else(|| fail(code, "jobs module: answer without parts", &secrets))?;
    let names: Vec<&str> = done.parts.iter().map(|p| p.name.as_str()).collect();
    worker::console_log!(
        "plugin.jobs_deployed parts={} skipped={} created={}",
        names.join(","),
        done.skipped.len(),
        done.created
    );
    Ok(done)
}

/// `POST /api/v1/plugins/jobs/deploy` (the route table checked `plugin.manage`, CSRF and the
/// body's fields; checked again here, as the owner's Cloudflare token is at stake).
///
/// # Errors
/// `auth.forbidden` without `plugin.manage`, `update.admin_disabled` for a session while the
/// owner's switch is off, `update.token_missing` for an API token without a pasted token, or
/// one of [`CODES`] (detail logged, token-free).
pub async fn route(ctx: &Ctx, p: &Principal, input: &Input) -> plumblog_model::Result<Reply> {
    p.require(Permission::ManagePlugins)?;
    // The updater's switch holds back every Cloudflare write from the admin (a session), this
    // one too. An owner API token (the `blog` CLI) is not held back: it carries its own
    // Cloudflare token and already holds that power; it never gets the remembered one.
    let from_admin = matches!(p, Principal::Session { .. });
    if from_admin && !super::update::admin_updates_on(ctx).await? {
        return Err(super::update::admin_disabled());
    }
    let remembered = Remembered::for_principal(p);
    let done = deploy_jobs(&ctx.env, input.str("token"), remembered, None).await?;
    Ok(Reply::json(200, answer(&done).to_string()))
}

/// The answer as shape `plugin_jobs_deploy`.
fn answer(done: &JobsDeployed) -> Value {
    let parts: Vec<Value> = done
        .parts
        .iter()
        .map(|p| serde_json::json!({"name": p.name, "version": p.version}))
        .collect();
    let skipped: Vec<Value> = done
        .skipped
        .iter()
        .map(|s| serde_json::json!({"name": s.name, "reason": s.reason}))
        .collect();
    serde_json::json!({"parts": parts, "skipped": skipped, "created": done.created})
}

#[cfg(test)]
mod tests;
