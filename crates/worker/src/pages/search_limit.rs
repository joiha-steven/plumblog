//! The per-address limit on searches wasm answers (`plumblog_model::api::RateLimit::search`,
//! docs/ARCHITECTURE.md, Rate limits). entry.mjs answers cache hits before wasm, so only
//! misses count. Every miss is counted; one over the limit is still answered when it carries
//! a session or API token that validates (checked only then, so a request under the limit
//! costs no D1 read, and a forged `Cookie` or `Authorization` header buys nothing). A refusal
//! writes no system log entry (a bot would turn its refusals into D1 writes): one Worker log
//! line with the request id, never the address.

use plumblog_auth::ratelimit::ip_key;
use plumblog_model::api::RateLimit;
use plumblog_model::plan::Plan;

/// The search binding as declared. A search under it never reads the plan from D1; the period is
/// the same on every plan (`plumblog_model::plan` tests).
const SEARCH: RateLimit = RateLimit {
    binding: plumblog_model::api::SEARCH_LIMIT_BINDING,
    limit: Plan::Free.limits().search_rate.limit,
    period: Plan::Free.limits().search_rate.period,
};
use plumblog_model::{ErrorCode, RequestId};
use plumblog_store::SettingsStore;

use worker::{Env, Headers, Request, Response, Result};

use super::core_text;
use super::routes::{self, Route};
use crate::api::{Ctx, Principal, resolve_read_only};
use crate::d1::D1Store;
use crate::keys;
use crate::limits;
use crate::webcrypto::WebCrypto;

/// The 429 for this search when its address is over the limit, else `None` (also whenever
/// the limit cannot be checked: no address, no crypto, no binding).
pub async fn refused(req: &Request, env: &Env, path: &str) -> Result<Option<Response>> {
    let headers = req.headers();
    let crypto = WebCrypto::new().ok();
    let id = crate::api::request_id(req, crypto.as_ref());
    let rid = id.as_str();
    let Some(crypto) = crypto else {
        worker::console_error!("[{rid}] search limit skipped: no WebCrypto");
        return Ok(None);
    };
    let prefix = match headers.get("cf-connecting-ip")?.as_deref().map(ip_key) {
        Some(Ok(p)) => p,
        // Cloudflare always sets it; without it every client would share one key.
        Some(Err(e)) => {
            worker::console_error!("[{rid}] search limit skipped: {e}");
            return Ok(None);
        }
        None => {
            worker::console_error!("[{rid}] search limit skipped: no CF-Connecting-IP");
            return Ok(None);
        }
    };
    // An HMAC under a key outside D1 and the code, never a bare hash of the address.
    let hashed = match crate::limit_key::search_key(env, now_ms(), rid).await {
        Ok(k) => crate::limit_key::mac(&k, &prefix).await,
        Err(e) => Err(e),
    };
    let hash = match hashed {
        Ok(h) => h,
        Err(e) => {
            worker::console_error!("[{rid}] search limit skipped: {e}");
            return Ok(None);
        }
    };
    let key = limits::search_key(&hash);
    if limits::allows_first(env, SEARCH, &key, rid).await {
        return Ok(None);
    }
    // Over the free numbers: a paid site has more, and only now is the plan worth knowing.
    let paid = RateLimit::search(cached_plan(env, rid).await);
    if limits::allows_over(env, paid, &key, rid).await {
        return Ok(None);
    }
    if (headers.has("cookie")? || headers.has("authorization")?)
        && signed_in(req, env, crypto, &id).await
    {
        return Ok(None);
    }
    worker::console_log!("[{rid}] search.rate_limited");
    let path_lang = match routes::parse(path) {
        Route::Search { lang } => lang,
        _ => None,
    };
    let lang = refusal_lang(
        path_lang.as_deref(),
        headers.get("accept-language")?.as_deref(),
    );
    let h = Headers::new();
    h.set("content-type", "text/plain; charset=utf-8")?;
    h.set("cache-control", "no-store")?;
    h.set("retry-after", &SEARCH.period.to_string())?;
    h.set("content-language", &lang)?;
    let body = core_text(&lang, keys::SEARCH_RATE_LIMITED);
    Ok(Some(Response::ok(body)?.with_status(429).with_headers(h)))
}

/// How long an isolate trusts the plan it read: a flood over the limit costs one D1 read per
/// isolate per period, and a plan chosen in Settings applies within it.
const PLAN_TTL_MS: i64 = 10_000;

thread_local! {
    static PLAN: std::cell::Cell<Option<(Plan, i64)>> = const { std::cell::Cell::new(None) };
}

/// The plan read at `read_at`, while it may still be used at `now`.
fn fresh(cached: Option<(Plan, i64)>, now: i64) -> Option<Plan> {
    cached
        .filter(|(_, read_at)| (0..PLAN_TTL_MS).contains(&(now - read_at)))
        .map(|(plan, _)| plan)
}

/// [`stored_plan`], read at most once per [`PLAN_TTL_MS`] in this isolate.
async fn cached_plan(env: &Env, rid: &str) -> Plan {
    let now = now_ms();
    if let Some(plan) = fresh(PLAN.get(), now) {
        return plan;
    }
    let plan = stored_plan(env, rid).await;
    PLAN.set(Some((plan, now)));
    plan
}

/// The stored plan; a failed read is logged and means free, the lower limit.
async fn stored_plan(env: &Env, rid: &str) -> Plan {
    let stored = match env.d1("DB") {
        Ok(db) => D1Store::new(db)
            .get_setting(plumblog_model::plan::PLAN_SETTING)
            .await
            .map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match stored {
        Ok(v) => Plan::from_value_json(v.as_deref()),
        Err(e) => {
            worker::console_error!("[{rid}] search limit: reading the plan, using free: {e}");
            Plan::Free
        }
    }
}

/// True when `req` carries a session or API token that validates now (read only: no renewal,
/// no cookie). Anything else, a storage error included, is anonymous: the refusal stands.
async fn signed_in(req: &Request, env: &Env, crypto: WebCrypto, id: &RequestId) -> bool {
    let rid = id.as_str();
    let db = match env.d1("DB") {
        Ok(db) => db,
        Err(e) => {
            worker::console_error!("[{rid}] search limit: D1 binding: {e}");
            return false;
        }
    };
    let ctx = Ctx {
        store: D1Store::new(db),
        crypto,
        env: env.clone(),
        now: i64::try_from(worker::Date::now().as_millis()).unwrap_or(0),
        request_id: id.clone(),
        ip: None,
        request_origin: String::new(),
        device: None,
        write_day: std::cell::RefCell::default(),
        plan: std::cell::Cell::default(),
    };
    match resolve_read_only(&ctx, req).await {
        Ok(Principal::Anonymous { .. }) => false,
        // A media-clean token reaches nothing but its routes, this exemption included.
        Ok(p) => p.user().is_ok(),
        Err(e) if e.code == ErrorCode::Unauthenticated => false,
        Err(e) => {
            worker::console_error!("[{rid}] search limit: resolving the caller: {e}");
            false
        }
    }
}

/// The language of a refusal without reading the site's settings: the path's (`/vi/search`),
/// else the first `Accept-Language` tag the core locales have (nearest match, `zh-TW` is
/// `zh-hant`), else English.
pub(crate) fn refusal_lang(path_lang: Option<&str>, accept: Option<&str>) -> String {
    refusal_lang_in(&crate::reader_locales::langs(), path_lang, accept)
}

fn refusal_lang_in(
    available: &[&'static str],
    path_lang: Option<&str>,
    accept: Option<&str>,
) -> String {
    let known = |l: &str| plumblog_i18n::best_match(l, available);
    let from_header = || {
        accept
            .unwrap_or_default()
            .split(',')
            .find_map(|tag| known(tag.split(';').next().unwrap_or_default().trim()))
    };
    path_lang
        .and_then(known)
        .or_else(from_header)
        .unwrap_or("en")
        .to_owned()
}

/// Now, for the one time the search limiter's key may have to be made (`generated_keys`).
fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::{refusal_lang, refusal_lang_in};

    #[test]
    fn refusal_language_path_then_header_then_english() {
        assert_eq!(refusal_lang(Some("vi"), Some("en-US")), "vi");
        assert_eq!(refusal_lang(None, Some("fr;q=0.9, vi-VN;q=0.8")), "vi");
        assert_eq!(refusal_lang(None, Some("VI")), "vi");
        assert_eq!(refusal_lang(Some("xx"), Some("fr")), "en");
        assert_eq!(refusal_lang(None, None), "en");
        assert_eq!(refusal_lang(None, Some("")), "en");
    }

    #[test]
    fn refusal_language_matches_regions_and_chinese_scripts() {
        let all = ["en", "es", "vi", "zh-hans", "zh-hant"];
        assert_eq!(
            refusal_lang_in(&all, None, Some("zh-TW,zh;q=0.9")),
            "zh-hant"
        );
        assert_eq!(refusal_lang_in(&all, None, Some("zh-CN")), "zh-hans");
        assert_eq!(refusal_lang_in(&all, None, Some("es-419")), "es");
        assert_eq!(
            refusal_lang_in(&all, Some("zh-hant"), Some("vi")),
            "zh-hant"
        );
        assert_eq!(
            refusal_lang_in(&["en", "zh-hans"], None, Some("zh-TW")),
            "en"
        );
    }
}
