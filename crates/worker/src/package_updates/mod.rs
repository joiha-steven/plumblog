//! The daily check for updates of installed themes and plugins (decisions
//! 2026-12-08-package-updates, 2026-12-10-plugin-updates).
//!
//! A theme or plugin that names an `update_url` in its `theme.toml` or `plugin.toml` is asked, at
//! most once a UTC day, for its update index; the newest offer a site may take
//! (`plumblog_model::package_index::pick_any`: strictly newer, fits the core's api for that kind,
//! allowed from the installed version) is cached in R2 for the admin to show (a plugin under
//! `plugin:<id>`). Nothing is installed here. Off while anonymity mode is on (the request
//! would tell the publisher this site exists), and the request carries nothing of the site
//! (`fetch`). Best effort: a failure is logged with a code and cached for the id, never raised.

pub mod auto;
pub(crate) mod fetch;
mod index;
#[cfg(test)]
mod perf;
pub(crate) mod plan;

use plumblog_model::ErrorCode;
use plumblog_model::api::ANONYMITY_SETTING;
use plumblog_model::package::Version;
use plumblog_model::package_index::pick_any;
use plumblog_model::package_store::{PackageKind, ThemeRef};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_store::SettingsStore;
use plumblog_store::anonymity;
use plumblog_syslog::Scope;
use worker::js_sys::{Function, Object, Reflect};
use worker::wasm_bindgen::JsValue;
use worker::wasm_bindgen_futures::JsFuture;
use worker::{Bucket, Env, console_error, console_log};

use crate::d1::D1Store;
use crate::theme_package::BUCKET;
use fetch::{Budget, FetchError, Wire, get_capped};
use plan::Found;

/// The job's name in the subrequest log (`subrequests::lap`).
pub const PACKAGE_UPDATES_JOB: &str = "package_updates.daily";
/// R2 key of the day mark: `{"day": "YYYY-MM-DD"}`, written before the check.
const DAY_KEY: &str = "_plumblog/package-updates/day.json";
/// R2 key of the result the admin reads.
const CACHE_KEY: &str = "_plumblog/package-updates/cache.json";
/// Packages (themes and plugins together) checked in one day; the rest wait for the next
/// (oldest-checked go first).
pub const MAX_IDS: usize = 8;
/// An index body over this is refused.
pub const INDEX_CAP: usize = 64 * 1024;
/// Calls the job makes whatever the ids: the anonymity read, the day mark's read and write, the
/// installed list, the cache read and the cache write.
const FIXED_CALLS: u32 = 6;
/// The `job.run` entry a failed run writes (one D1 call), kept apart like the cache write.
const FAILURE_ENTRY: u32 = 1;
/// Below this many spare calls the job does not start (and does not mark the day): it needs the
/// fixed calls, the failure entry and one id's document read and index fetch.
pub const MIN_LEFT: u32 = FIXED_CALLS + FAILURE_ENTRY + 2;
/// The most calls the job may use in one run (`jobs::run` gives it these, if the run has them):
/// the fixed calls, the failure entry and about two ids with redirects. Installed themes and
/// plugins share it and rotate through the days, oldest-checked first.
pub const MAX_CALLS: u32 = 16 + FAILURE_ENTRY;

/// The daily check, given `left` subrequests; returns the calls it used.
pub async fn daily(
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    scheduled_ms: f64,
    now_ms: u64,
    left: u32,
) -> u32 {
    let prefix = scope.log_prefix();
    if left < MIN_LEFT {
        console_log!("{prefix} package_updates skipped budget left={left}");
        return 0;
    }
    // The cache write and the failure entry are kept back from the ids.
    let mut budget = Budget::new(left, 1 + FAILURE_ENTRY);
    let wire = Wire::new(|n| {
        env.var(n)
            .ok()
            .map(|v| v.to_string())
            .filter(|s| !s.is_empty())
    });
    let ran = run(
        env,
        store,
        &wire,
        &prefix,
        scheduled_ms,
        now_ms,
        &mut budget,
    )
    .await;
    let fault = match ran {
        Ok(None) => None,
        Ok(Some(f)) => Some((f.kind.as_str(), f.id, f.why)),
        Err(e) => {
            console_error!("{prefix} package_updates failed: {e}");
            Some(("run", String::new(), e))
        }
    };
    if let Some((what, id, why)) = fault {
        // One row for the run, however many ids failed, from the call kept back for it.
        if budget.spend_reserved() {
            let fields: Vec<(&str, &str)> = [("what", what), ("id", &id), ("why", &why)]
                .into_iter()
                .filter(|(_, v)| !v.is_empty())
                .collect();
            let code = ErrorCode::PackageUpdatesFailed;
            crate::jobs::record_failure(store, scope, PACKAGE_UPDATES_JOB, code, &fields).await;
        } else {
            console_error!("{prefix} package_updates failure entry skipped: no call left");
        }
    }
    budget.used()
}

/// The first package whose check failed in a run.
struct Failed {
    kind: PackageKind,
    id: String,
    why: String,
}

/// The first failed package of `fresh` (by cache key): a missing update address is no fault, a
/// package just has none.
fn first_failure(fresh: &[(String, Found)]) -> Option<Failed> {
    fresh.iter().find_map(|(key, f)| {
        let why = f.error.as_deref().filter(|c| *c != "no_update_url")?;
        let (kind, id) = key
            .strip_prefix("plugin:")
            .map_or((PackageKind::Theme, key.as_str()), |id| {
                (PackageKind::Plugin, id)
            });
        Some(Failed {
            kind,
            id: id.to_owned(),
            why: why.to_owned(),
        })
    })
}

async fn run(
    env: &Env,
    store: &D1Store,
    wire: &Wire,
    prefix: &str,
    scheduled_ms: f64,
    now_ms: u64,
    budget: &mut Budget,
) -> Result<Option<Failed>, String> {
    budget.spend();
    let anonymous = store
        .get_setting(ANONYMITY_SETTING)
        .await
        .map_err(|e| format!("anonymity setting: {e}"))?;
    if anonymity::is_on(anonymous.as_deref()) {
        console_log!("{prefix} package_updates skipped anonymity");
        return Ok(None);
    }
    let bucket = env
        .bucket(BUCKET)
        .map_err(|e| format!("{BUCKET} binding: {e}"))?;
    if !mark_day(env, &bucket, budget, &plan::utc_day(scheduled_ms)).await? {
        console_log!("{prefix} package_updates skipped day");
        return Ok(None);
    }
    budget.spend();
    let rows = store
        .installed_packages()
        .await
        .map_err(|e| format!("installed packages: {e}"))?;
    let heads: Vec<plan::Head> = [PackageKind::Theme, PackageKind::Plugin]
        .into_iter()
        .flat_map(|kind| {
            let of: Vec<_> = rows
                .iter()
                .filter(|(k, _)| *k == kind)
                .map(|(_, r)| r.clone())
                .collect();
            plan::heads(kind, &of)
        })
        .collect();
    budget.spend();
    let cached = read(&bucket, CACHE_KEY, 1 << 20).await?;
    let prev = plan::previous(cached.as_deref());
    let mut fresh: Vec<(String, Found)> = Vec::new();
    for head in plan::oldest_first(&heads, &prev, MAX_IDS) {
        let from = head.version.clone();
        let url = match document_url(&bucket, budget, head, prefix).await {
            Doc::Url(u) => u,
            Doc::Failed(code) => {
                fresh.push((head.key(), Found::failed(&from, code)));
                continue;
            }
            Doc::Budget => {
                console_log!("{prefix} package_updates stopped budget");
                break;
            }
        };
        let found = match check(wire, head, &url, budget, prefix).await {
            Ok(f) => f,
            Err(FetchError::Budget) => {
                console_log!("{prefix} package_updates stopped budget");
                break;
            }
            Err(e) => Found::failed(&from, &e.code()),
        };
        if let Some(why) = &found.error {
            console_error!(
                "{prefix} package_updates failed id={} why={why}",
                head.key()
            );
        }
        fresh.push((head.key(), found));
    }
    let keys: Vec<String> = heads.iter().map(plan::Head::key).collect();
    let installed: Vec<(&str, &str)> = keys
        .iter()
        .zip(&heads)
        .map(|(k, h)| (k.as_str(), h.version.as_str()))
        .collect();
    let checked = fresh.len();
    let updates = fresh.iter().filter(|(_, f)| f.update.is_some()).count();
    if let Some(body) = plan::merge(&prev, &installed, &fresh, now_ms) {
        if !budget.spend_reserved() {
            return Err("no subrequest left to write the cache".to_owned());
        }
        crate::subrequests::count();
        bucket
            .put(CACHE_KEY, body)
            .execute()
            .await
            .map_err(|e| format!("write {CACHE_KEY}: {e}"))?;
    }
    console_log!("{prefix} package_updates checked={checked} updates={updates}");
    Ok(first_failure(&fresh))
}

/// What reading a theme's stored document gave.
enum Doc {
    Url(String),
    /// Nothing to fetch: the code the id's cache entry carries (and the log, when it is a fault).
    Failed(&'static str),
    /// No subrequest left.
    Budget,
}

/// The index address of `head`'s package, from its stored document (logged by cache key).
async fn document_url(
    bucket: &Bucket,
    budget: &mut Budget,
    head: &plan::Head,
    prefix: &str,
) -> Doc {
    let key = head.key();
    let Some(r) = ThemeRef::new(head.kind, &head.id, &head.version, &head.hash) else {
        console_error!("{prefix} package_updates failed id={key} why=reference");
        return Doc::Failed("reference");
    };
    if !budget.spend() {
        return Doc::Budget;
    }
    match read(bucket, &r.doc_key(), MAX_DOCUMENT).await {
        Ok(Some(doc)) => plan::update_url(&doc, head.kind).map_or_else(
            || {
                console_log!("{prefix} package_updates skip id={key} why=no_update_url");
                Doc::Failed("no_update_url")
            },
            Doc::Url,
        ),
        Ok(None) => {
            console_error!("{prefix} package_updates failed id={key} why=no_document");
            Doc::Failed("no_document")
        }
        Err(e) => {
            console_error!("{prefix} package_updates failed id={key} why=document: {e}");
            Doc::Failed("document")
        }
    }
}

/// Fetches and reads one package's index and picks its update, held to its kind's api.
async fn check(
    wire: &Wire,
    head: &plan::Head,
    url: &str,
    budget: &mut Budget,
    prefix: &str,
) -> Result<Found, FetchError> {
    let (id, from) = (head.id.as_str(), head.version.as_str());
    let bytes = get_capped(wire, url, INDEX_CAP, budget).await?;
    let error = |code: &str| Found {
        from: from.to_owned(),
        update: None,
        error: Some(code.to_owned()),
    };
    let parsed = match index::parse(&bytes, id) {
        Ok(p) => p,
        Err(e) => return Ok(error(e.code())),
    };
    for i in &parsed.bad {
        console_log!("{prefix} package_updates skip id={id} offer=#{i} why=shape");
    }
    let Ok(active) = Version::parse(from) else {
        return Ok(error("version"));
    };
    let choice = pick_any(&parsed.offers, &active, plan::apis(head.kind));
    for (version, why) in &choice.skipped {
        let why = plan::skip_code(*why);
        console_log!("{prefix} package_updates skip id={id} version={version} why={why}");
    }
    Ok(Found {
        from: from.to_owned(),
        update: choice.update,
        error: None,
    })
}

/// The object's text; `None` when absent; an error when unreadable or over `cap` bytes.
async fn read(bucket: &Bucket, key: &str, cap: usize) -> Result<Option<String>, String> {
    Ok(read_with_etag(bucket, key, cap).await?.map(|(t, _)| t))
}

async fn read_with_etag(
    bucket: &Bucket,
    key: &str,
    cap: usize,
) -> Result<Option<(String, String)>, String> {
    crate::subrequests::count();
    let Some(obj) = bucket
        .get(key)
        .execute()
        .await
        .map_err(|e| format!("get {key}: {e}"))?
    else {
        return Ok(None);
    };
    if obj.size() > cap as u64 {
        return Err(format!("{key} is {} bytes, over {cap}", obj.size()));
    }
    let etag = obj.etag();
    let text = obj
        .body()
        .ok_or_else(|| format!("{key} has no body"))?
        .text()
        .await
        .map_err(|e| format!("read {key}: {e}"))?;
    Ok(Some((text, etag)))
}

/// Marks `day` as checked, as update-cron.mjs does: the mark is written before the check with a
/// conditional put, so two runs the same day (or two isolates racing) never both check, and a
/// failed check waits for tomorrow. `false` when the day is already marked or lost the race.
async fn mark_day(
    env: &Env,
    bucket: &Bucket,
    budget: &mut Budget,
    day: &str,
) -> Result<bool, String> {
    budget.spend();
    let etag = match read_with_etag(bucket, DAY_KEY, 1024).await? {
        Some((text, etag)) => {
            let marked = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("day")?.as_str().map(str::to_owned));
            if marked.as_deref() == Some(day) {
                return Ok(false);
            }
            Some(etag)
        }
        None => None,
    };
    budget.spend();
    crate::subrequests::count();
    let body = serde_json::json!({ "day": day }).to_string();
    put_if(env, DAY_KEY, &body, etag.as_deref()).await
}

/// R2 `put` that only takes effect if the object still has `etag` (or, with none, is still
/// absent: `If-None-Match: *`); `false` when the condition failed (R2 answers null). The
/// `worker` crate's put cannot say "absent", so this calls the binding itself.
async fn put_if(env: &Env, key: &str, body: &str, etag: Option<&str>) -> Result<bool, String> {
    let js = |e: JsValue| format!("{e:?}");
    let bucket = Reflect::get(env, &JsValue::from_str(BUCKET)).map_err(js)?;
    let only_if: JsValue = if let Some(etag) = etag {
        let o = Object::new();
        Reflect::set(&o, &"etagMatches".into(), &etag.into()).map_err(js)?;
        o.into()
    } else {
        let h = worker::web_sys::Headers::new().map_err(js)?;
        h.set("if-none-match", "*").map_err(js)?;
        h.into()
    };
    let options = Object::new();
    Reflect::set(&options, &"onlyIf".into(), &only_if).map_err(js)?;
    let put: Function = Reflect::get(&bucket, &"put".into()).map_err(js)?.into();
    let promise = put
        .call3(&bucket, &key.into(), &body.into(), &options)
        .map_err(js)?;
    let stored = JsFuture::from(worker::js_sys::Promise::from(promise))
        .await
        .map_err(js)?;
    Ok(!stored.is_null())
}
