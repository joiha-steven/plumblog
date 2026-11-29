//! The per-address limit on searches wasm answers (`plumblog_model::api::SEARCH_LIMIT`,
//! docs/ARCHITECTURE.md, Rate limits). entry.mjs answers cache hits before wasm, so only
//! misses count. Signed-in requests are never limited. A refusal reads nothing from D1 and
//! writes no system log entry (a bot would turn its refusals into D1 writes): one Worker log
//! line with the request id, never the address.

use plumblog_auth::Crypto;
use plumblog_auth::base64url;
use plumblog_auth::ratelimit::ip_key;
use plumblog_model::api::SEARCH_LIMIT;
use worker::{Env, Headers, Request, Response, Result};

use super::routes::{self, Route};
use super::{core_text, source};
use crate::keys;
use crate::limits;
use crate::webcrypto::WebCrypto;

/// The 429 for this search when its address is over the limit, else `None` (also whenever
/// the limit cannot be checked: no address, no crypto, no binding).
pub async fn refused(req: &Request, env: &Env, path: &str) -> Result<Option<Response>> {
    let headers = req.headers();
    if headers.has("cookie")? || headers.has("authorization")? {
        return Ok(None);
    }
    let crypto = WebCrypto::new().ok();
    let rid = crate::api::request_id(req, crypto.as_ref());
    let rid = rid.as_str();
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
    let hash = match crypto.sha256(prefix.as_bytes()).await {
        Ok(h) => base64url::hex(&h),
        Err(e) => {
            worker::console_error!("[{rid}] search limit skipped: {e}");
            return Ok(None);
        }
    };
    if limits::allows(env, SEARCH_LIMIT, &limits::search_key(&hash), rid).await {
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
    h.set("retry-after", &SEARCH_LIMIT.period.to_string())?;
    h.set("content-language", &lang)?;
    let body = core_text(&lang, keys::SEARCH_RATE_LIMITED);
    Ok(Some(Response::ok(body)?.with_status(429).with_headers(h)))
}

/// The language of a refusal without reading the site's settings: the path's (`/vi/search`),
/// else the first `Accept-Language` tag (or its primary subtag) the core locales have, else
/// English.
fn refusal_lang(path_lang: Option<&str>, accept: Option<&str>) -> String {
    let known = |l: &str| {
        source::CORE_LOCALES
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(l))
            .map(|(name, _)| (*name).to_owned())
    };
    if let Some(l) = path_lang.and_then(known) {
        return l;
    }
    for tag in accept.unwrap_or_default().split(',') {
        let tag = tag.split(';').next().unwrap_or_default().trim();
        let primary = tag.split('-').next().unwrap_or_default();
        if let Some(l) = known(tag).or_else(|| known(primary)) {
            return l;
        }
    }
    "en".to_owned()
}

#[cfg(test)]
mod tests {
    use super::refusal_lang;

    #[test]
    fn refusal_language_path_then_header_then_english() {
        assert_eq!(refusal_lang(Some("vi"), Some("en-US")), "vi");
        assert_eq!(refusal_lang(None, Some("fr;q=0.9, vi-VN;q=0.8")), "vi");
        assert_eq!(refusal_lang(None, Some("VI")), "vi");
        assert_eq!(refusal_lang(Some("xx"), Some("fr")), "en");
        assert_eq!(refusal_lang(None, None), "en");
        assert_eq!(refusal_lang(None, Some("")), "en");
    }
}
