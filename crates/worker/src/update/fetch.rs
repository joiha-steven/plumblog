//! Outbound HTTP for the updater: a timeout on every call, each one counted as a subrequest,
//! redirects never followed blindly, and bodies read only up to a cap. Errors carry the
//! error's name or status, never the request (it may hold a token).

use worker::js_sys::{self, Reflect, Uint8Array};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::wasm_bindgen_futures::JsFuture;
use worker::web_sys::{AbortSignal, Headers, RequestInit, Response, WorkerGlobalScope};

use super::config::Bases;

/// Per request. GitHub and the Cloudflare API answer in well under a second; a release file
/// of a few hundred KB from GitHub's CDN too.
pub const TIMEOUT_MS: u32 = 15_000;
/// Hops a download may take (GitHub uses one).
const MAX_REDIRECTS: u8 = 3;
/// Sent to GitHub, which refuses API calls without one.
pub const USER_AGENT: &str = "plumblog-updater";

/// A request that did not get an answer worth reading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// No answer (timeout, DNS, refused): the error's name only.
    Network(String),
    /// A redirect to a place [`Bases::download_allowed`] refuses, or too many.
    Redirect,
    /// A body over the caller's cap.
    TooLarge,
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(n) => write!(f, "network: {n}"),
            Self::Redirect => f.write_str("redirect refused"),
            Self::TooLarge => f.write_str("body too large"),
        }
    }
}

fn js(e: &JsValue) -> FetchError {
    FetchError::Network(
        Reflect::get(e, &JsValue::from_str("name"))
            .ok()
            .and_then(|n| n.as_string())
            .unwrap_or_else(|| "fetch failed".into()),
    )
}

/// One request; redirects come back as they are (`redirect: "manual"`).
///
/// # Errors
/// [`FetchError::Network`].
pub async fn send(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&JsValue>,
) -> Result<Response, FetchError> {
    let h = Headers::new().map_err(|e| js(&e))?;
    for (k, v) in headers {
        h.set(k, v).map_err(|e| js(&e))?;
    }
    let init = RequestInit::new();
    init.set_method(method);
    init.set_headers(&h);
    if let Some(b) = body {
        init.set_body(b);
    }
    Reflect::set(&init, &"redirect".into(), &"manual".into()).map_err(|e| js(&e))?;
    let signal = AbortSignal::timeout_with_u32(TIMEOUT_MS);
    init.set_signal(Some(&signal));
    crate::subrequests::count();
    let scope: WorkerGlobalScope = js_sys::global().unchecked_into();
    let res = JsFuture::from(scope.fetch_with_str_and_init(url, &init))
        .await
        .map_err(|e| js(&e))?;
    Ok(res.unchecked_into())
}

/// A release file: `GET url`, following redirects only where `bases` allows (HTTPS GitHub
/// hosts in production). The final answer is returned whatever its status.
///
/// # Errors
/// [`FetchError`].
pub async fn download(bases: &Bases, url: &str) -> Result<Response, FetchError> {
    let mut url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        if !bases.download_allowed(&url) {
            return Err(FetchError::Redirect);
        }
        let res = send("GET", &url, &[("user-agent", USER_AGENT)], None).await?;
        if !(300..400).contains(&res.status()) {
            return Ok(res);
        }
        url = res
            .headers()
            .get("location")
            .ok()
            .flatten()
            .ok_or(FetchError::Redirect)?;
    }
    Err(FetchError::Redirect)
}

/// The body, refused past `max` bytes (by `Content-Length` before reading, and by its size).
///
/// # Errors
/// [`FetchError`].
pub async fn bytes(res: &Response, max: usize) -> Result<Vec<u8>, FetchError> {
    let declared = res
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<usize>().ok());
    if declared.is_some_and(|n| n > max) {
        return Err(FetchError::TooLarge);
    }
    let buf = JsFuture::from(res.array_buffer().map_err(|e| js(&e))?)
        .await
        .map_err(|e| js(&e))?;
    let arr = Uint8Array::new(&buf);
    if arr.length() as usize > max {
        return Err(FetchError::TooLarge);
    }
    Ok(arr.to_vec())
}
