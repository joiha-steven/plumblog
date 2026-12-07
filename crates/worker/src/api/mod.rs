//! The JSON API under `/api/`. Every request goes through the same gate, in order:
//! CSRF (`Origin`, skipped for `Authorization: Bearer`, which a browser never sends on its
//! own), principal (who is asking), then the route, which checks its permission with
//! [`Principal::require`]. `/api/auth/*` is session only. Errors answer `{"error":"<stable code>"}` with a status and
//! log the detail with the request id; no user-facing text is produced here.

mod auth;
pub(crate) mod body;
pub(crate) mod demo;
mod fields;
pub(crate) mod limit;
mod mcp;
mod passkey;
pub(crate) mod preview;
mod principal;
pub(crate) mod site;
mod tokens;
pub(crate) mod v1;

use plumblog_auth::Crypto;
use plumblog_auth::base64url;
use plumblog_auth::device;
use plumblog_model::UserId;
use plumblog_model::{Error, ErrorCode, RequestId, Result};
use plumblog_store::LogStore;
use plumblog_syslog::{Event, EventKind, Scope};
use worker::{Env, Method, Request, Response};

use crate::d1::D1Store;
use crate::webcrypto::WebCrypto;
pub use mcp::PATH as MCP_PATH;
pub use principal::{Principal, resolve_read_only};

pub const PREFIX: &str = "/api/";

/// What every handler gets: storage, crypto and facts about this request.
pub struct Ctx {
    pub store: D1Store,
    pub crypto: WebCrypto,
    pub env: Env,
    pub now: i64,
    pub request_id: RequestId,
    /// `CF-Connecting-IP`, used only for the rate-limit key (hashed), never stored or logged.
    pub ip: Option<String>,
    /// This request's own origin (from the Host header): the CSRF check's reference while the
    /// site has no configured origin. Never used for passkeys or Turnstile (see `site`).
    pub request_origin: String,
    /// The known-device cookie as sent, unverified (`plumblog_auth::device`); only sign-in's
    /// site-wide cap reads it.
    pub device: Option<String>,
    /// The caller key, UTC day and rows reserved of a write the daily budget counts, set when
    /// it was allowed (`v1::write_limit`); `v1::settle_writes` trades the reservation for the
    /// request's rows.
    pub write_day: std::cell::RefCell<Option<(String, i64, i64)>>,
    /// The site's plan (`plumblog_model::plan`), read from D1 the first time a handler asks.
    pub plan: std::cell::Cell<Option<plumblog_model::plan::Plan>>,
}

impl Ctx {
    /// The plan the site's limits come from (`cloudflare_plan`; free while unset). One D1 read
    /// per request at most. A failed read is logged and means free, the lower limits.
    pub async fn plan(&self) -> plumblog_model::plan::Plan {
        if let Some(p) = self.plan.get() {
            return p;
        }
        let stored = match plumblog_store::SettingsStore::get_setting(
            &self.store,
            plumblog_model::plan::PLAN_SETTING,
        )
        .await
        {
            Ok(v) => v,
            Err(e) => {
                worker::console_error!(
                    "[{}] reading the plan failed, using free: {e}",
                    self.request_id.as_str()
                );
                None
            }
        };
        let p = plumblog_model::plan::Plan::from_value_json(stored.as_deref());
        self.plan.set(Some(p));
        p
    }

    /// An event of this request, by `actor`. Built through [`Scope`] so the request id is
    /// always set; subject and fields are redacted by the event builder.
    pub fn event(&self, kind: EventKind, actor: Option<UserId>) -> Event {
        Scope::new(self.request_id.clone(), actor).event(kind, u64::try_from(self.now).unwrap_or(0))
    }

    /// Appends one system log entry. A failing log never fails the request; it goes to the
    /// Worker log instead.
    pub async fn syslog(&self, event: Event) {
        let kind = event.kind();
        if let Err(e) = self.store.append(event).await {
            worker::console_error!(
                "[{}] syslog append {} failed: {e}",
                self.request_id.as_str(),
                kind.as_str()
            );
        }
    }
}

/// A successful answer.
pub struct Reply {
    pub status: u16,
    /// JSON object text; `None` for 204.
    pub body: Option<String>,
    /// `Set-Cookie` value, when the session changed.
    pub cookie: Option<String>,
    /// A second `Set-Cookie`: the known-device cookie a sign-in issues.
    pub device_cookie: Option<String>,
    /// Stored bytes instead of JSON (a media original); `body` is then `None`.
    pub raw: Option<Raw>,
}

/// Bytes handed to the runtime as a stream (an R2 object body), so they never pass through
/// Wasm memory.
pub struct Raw {
    pub body: worker::ResponseBody,
    pub mime: String,
    pub length: u64,
    /// A page the Worker rendered (the draft preview), with its render time in ms: framed by
    /// the editor, so it gets [`preview::CSP`] and `noindex` instead of the stored bytes' policy.
    pub page: Option<u64>,
}

impl Reply {
    #[must_use]
    pub fn json(status: u16, body: String) -> Self {
        Self {
            status,
            body: Some(body),
            cookie: None,
            device_cookie: None,
            raw: None,
        }
    }

    #[must_use]
    pub fn empty() -> Self {
        Self {
            status: 204,
            body: None,
            cookie: None,
            device_cookie: None,
            raw: None,
        }
    }

    /// 200 with `raw` as the body.
    #[must_use]
    pub fn raw(raw: Raw) -> Self {
        Self {
            status: 200,
            body: None,
            cookie: None,
            device_cookie: None,
            raw: Some(raw),
        }
    }

    #[must_use]
    pub fn with_cookie(mut self, cookie: String) -> Self {
        self.cookie = Some(cookie);
        self
    }

    #[must_use]
    pub fn with_device_cookie(mut self, cookie: String) -> Self {
        self.device_cookie = Some(cookie);
        self
    }
}

/// HTTP status for each stable code. Exhaustive, so a new code must pick one.
fn status(code: ErrorCode) -> u16 {
    match code {
        ErrorCode::InvalidInput
        | ErrorCode::PostPublishedInFuture
        | ErrorCode::RedirectFromInvalid
        | ErrorCode::RedirectFromLive
        | ErrorCode::RedirectLoop
        | ErrorCode::PasskeyInvalid
        | ErrorCode::WebhookUrlBlocked
        | ErrorCode::CommentName
        | ErrorCode::CommentBody
        | ErrorCode::CommentLinks
        | ErrorCode::CommentForm
        | ErrorCode::MultilangInvalid
        | ErrorCode::UpdateTokenMissing
        | ErrorCode::UpdateTokenInvalid
        // Cloudflare refused the pasted token: the owner must paste another one.
        | ErrorCode::UpdateTokenRejected
        | ErrorCode::UpdateAccountMismatch => 400,
        ErrorCode::Unauthenticated | ErrorCode::InvalidCredentials => 401,
        // A signed-in user must prove it again (adding or removing a passkey): not a dead
        // session, so not 401.
        ErrorCode::Forbidden
        | ErrorCode::SetupInvalid
        | ErrorCode::ResetExpired
        | ErrorCode::TurnstileRequired
        | ErrorCode::ReauthRequired
        | ErrorCode::CommentsClosed
        | ErrorCode::DemoReadOnly
        | ErrorCode::CommentCheckFailed => 403,
        ErrorCode::PostNotFound
        | ErrorCode::UserNotFound
        | ErrorCode::NotFound
        | ErrorCode::RouteNotFound => 404,
        ErrorCode::Conflict
        | ErrorCode::ThemeUnavailable
        | ErrorCode::LastOwner
        | ErrorCode::WebhookLimit
        | ErrorCode::MultilangSlugClash
        | ErrorCode::AnonymityOn
        | ErrorCode::MediaAnonymityOff
        | ErrorCode::MediaAnonymityFiles
        | ErrorCode::MediaCleanConflict
        | ErrorCode::MediaCleanMissing
        | ErrorCode::PostMultilangOff
        | ErrorCode::UpdateNeedsDeploy
        | ErrorCode::UpdateRunBusy
        | ErrorCode::UpdateRunMissing
        | ErrorCode::UpdateOlderRelease
        | ErrorCode::UpdateMinFrom
        | ErrorCode::UpdateCannotCancel
        | ErrorCode::UpdateCannotRollback
        | ErrorCode::UpdateProbeRefused
        | ErrorCode::UpdateRollbackFirst => 409,
        ErrorCode::InviteInvalid => 410,
        ErrorCode::LengthRequired => 411,
        ErrorCode::MediaTypeRefused => 415,
        // A size cap like the byte cap: the client must send less, not fix a field.
        ErrorCode::BodyTooLarge | ErrorCode::TooComplex | ErrorCode::MediaCleanTooMany => 413,
        ErrorCode::Locked
        | ErrorCode::CommentRateLimited
        | ErrorCode::RateLimited
        | ErrorCode::UploadQuota
        | ErrorCode::DailyWriteLimit
        | ErrorCode::LanguagesOverBudget
        | ErrorCode::LanguagesOverD1
        | ErrorCode::LanguagesOverSave => 429,
        // The pages.* codes are only ever logged; 500 if an API answer ever carries one.
        ErrorCode::Storage
        | ErrorCode::Internal
        | ErrorCode::WebhookSecretUnreadable
        | ErrorCode::PageStoreFailed
        | ErrorCode::PagePrerenderFailed
        | ErrorCode::PageCleanupFailed
        | ErrorCode::UpdateStateUnreadable => 500,
        ErrorCode::UpdateNotReady => 501,
        // The receiver (or the Cloudflare API) failed, not this server.
        // A release that fails its checks came from GitHub as it is: not the caller's input.
        ErrorCode::WebhookDeliveryFailed
        | ErrorCode::UpdateCloudflareError
        | ErrorCode::UpdateGithubUnreachable
        | ErrorCode::UpdateSignatureInvalid
        | ErrorCode::UpdateHashMismatch
        | ErrorCode::UpdatePackInvalid => 502,
        // The site is not set up for this yet (no configured origin, no WEBHOOK_KEY): not the
        // client's fault.
        ErrorCode::OriginMissing
        | ErrorCode::WebhookKeyInvalid
        | ErrorCode::CommentsUnavailable
        // R2 refused the plugin's marker write: a storage fault, worth a retry.
        | ErrorCode::PluginMarkerFailed
        | ErrorCode::PluginCleanupPending
        | ErrorCode::DailyLimit => 503,
    }
}

/// The body cap of this request: the preview's, or its route's narrowed to the plan.
async fn body_cap(ctx: &Ctx, method: &Method, path: &str) -> usize {
    if path == preview::PATH {
        preview::MAX_BODY
    } else {
        narrow_by_plan(ctx, v1::max_body(method, path)).await
    }
}

/// The body cap of a media route narrowed to the site's plan: the route table holds the largest
/// any plan takes (`api::MAX_MEDIA_BODY`, `api::MAX_VARIANT_BODY`), the limits table what this
/// plan takes. Any other route keeps its cap, and reads nothing from D1.
async fn narrow_by_plan(ctx: &Ctx, max: usize) -> usize {
    if max != plumblog_model::api::MAX_MEDIA_BODY && max != plumblog_model::api::MAX_VARIANT_BODY {
        return max;
    }
    let l = ctx.plan().await.limits();
    if max == plumblog_model::api::MAX_MEDIA_BODY {
        l.media_body_max
    } else {
        l.variant_body_max
    }
}

/// A raw `/api/v1` body, read only after [`v1::check_before_body`] passes, so a refused
/// upload is never read.
async fn raw_v1_body(
    ctx: &Ctx,
    principal: &Principal,
    method: &Method,
    path: &str,
    req: &mut Request,
    max: usize,
) -> Result<Vec<u8>> {
    let content_type = req.headers().get("content-type").ok().flatten();
    v1::check_before_body(ctx, principal, method, path, content_type.as_deref()).await?;
    read_body(req, max).await
}

/// The answer of an `/api/v1` route. `(max, raw)`: the body cap and whether the body is raw bytes
/// (an upload, which the browser may have scrubbed: then nobody here reads it).
async fn v1_reply(
    ctx: &Ctx,
    principal: &Principal,
    method: &Method,
    path: &str,
    req: &mut Request,
    (max, raw): (usize, bool),
    body: Vec<u8>,
) -> Result<Reply> {
    let reply = if scrubbed_upload(req, method, path, raw)? {
        scrubbed_v1(ctx, principal, method, path, req, max).await?
    } else if raw && v1::part_body(method, path) {
        part_v1(ctx, principal, method, path, req, max).await?
    } else {
        let body = if raw {
            raw_v1_body(ctx, principal, method, path, req, max).await?
        } else {
            body
        };
        let query = query_of(req)?;
        v1::dispatch(ctx, principal, method, path, &query, body).await?
    };
    Ok(demo::scrub(principal.is_demo(), method, path, reply))
}

/// Whether this request is `POST /api/v1/media?scrubbed=true`.
fn scrubbed_upload(req: &Request, method: &Method, path: &str, raw: bool) -> Result<bool> {
    Ok(raw
        && *method == Method::Post
        && path == "/api/v1/media"
        && query_of(req)?
            .iter()
            .any(|(k, v)| k == "scrubbed" && v == "true"))
}

/// An upload whose body the browser scrubbed: the access and limit checks of a raw body, then the
/// request body itself goes to R2 as a stream (see `media::upload_scrubbed`), never read here.
async fn scrubbed_v1(
    ctx: &Ctx,
    principal: &Principal,
    method: &Method,
    path: &str,
    req: &mut Request,
    max: usize,
) -> Result<Reply> {
    let content_type = req.headers().get("content-type").ok().flatten();
    v1::check_before_body(ctx, principal, method, path, content_type.as_deref()).await?;
    // The length must be declared (and is within `max`): a stream of unknown length cannot be put.
    if !declared_length(req, max)? {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "an upload needs a body",
        ));
    }
    let len: usize = req
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| Error::new(ErrorCode::LengthRequired, "body without Content-Length"))?;
    if len == 0 {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "an upload needs a body",
        ));
    }
    let stream = req
        .inner()
        .body()
        .ok_or_else(|| Error::new(ErrorCode::InvalidInput, "an upload needs a body"))?;
    let query = query_of(req)?;
    v1::dispatch_scrubbed(ctx, principal, path, &query, stream, len).await
}

/// A part of an upload in parts: the access and limit checks of a raw body, then the request
/// body goes to R2 as a stream (see `media_upload::part`, which checks its exact length first).
async fn part_v1(
    ctx: &Ctx,
    principal: &Principal,
    method: &Method,
    path: &str,
    req: &mut Request,
    max: usize,
) -> Result<Reply> {
    v1::check_before_body(ctx, principal, method, path, None).await?;
    // The length must be declared (and is within `max`): R2 takes a stream of known length only.
    if !declared_length(req, max)? {
        return Err(Error::new(ErrorCode::LengthRequired, "a part needs a body"));
    }
    let len: usize = req
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| Error::new(ErrorCode::LengthRequired, "body without Content-Length"))?;
    let stream = req
        .inner()
        .body()
        .ok_or_else(|| Error::new(ErrorCode::InvalidInput, "a part needs a body"))?;
    v1::dispatch_part(ctx, principal, path, stream, len).await
}

/// The request's query pairs.
fn query_of(req: &Request) -> Result<Vec<(String, String)>> {
    let url = req
        .url()
        .map_err(|e| Error::new(ErrorCode::Internal, format!("request url: {e}")))?;
    Ok(url.query_pairs().into_owned().collect())
}

/// `Retry-After` seconds for a write limit, so a client told when to retry does not hammer:
/// the minute's period, or the seconds to the day's reset (`resets_at`, rounded up).
fn retry_after(e: &Error) -> Option<i64> {
    match e.code {
        ErrorCode::RateLimited => Some(i64::from(plumblog_model::plan::FREE.write_rate.period)),
        // Until the next 00:00 UTC, when the Free plan's daily D1 limits start over.
        ErrorCode::DailyLimit => {
            let at = e.numbers.iter().find(|(n, _)| *n == "resets_at");
            Some(wait_until(at.map_or(0, |(_, ms)| *ms), now_ms()))
        }
        // The language refusals carry `resets_at` only when waiting for the day helps.
        ErrorCode::DailyWriteLimit
        | ErrorCode::LanguagesOverBudget
        | ErrorCode::LanguagesOverD1 => {
            let resets_at = e.numbers.iter().find(|(k, _)| *k == "resets_at")?.1;
            let now = i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX);
            Some(((resets_at - now).max(0) + 999) / 1000).map(|s| s.max(1))
        }
        _ => None,
    }
}

fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(0)
}

/// Whole seconds from `now` to `at` (both ms), rounded up, within 1 s and one day.
fn wait_until(at: i64, now: i64) -> i64 {
    ((at - now + 999) / 1000).clamp(1, 86_400)
}

pub(crate) fn request_id(req: &Request, crypto: Option<&WebCrypto>) -> RequestId {
    if let Some(id) = req
        .headers()
        .get("cf-ray")
        .ok()
        .flatten()
        .and_then(|r| RequestId::parse(&r))
    {
        return id;
    }
    let mut b = [0u8; 8];
    let random = crypto.is_some_and(|c| c.random_bytes(&mut b).is_ok());
    let text = if random {
        base64url::hex(&b)
    } else {
        "no-request-id".to_owned()
    };
    RequestId::parse(&text).unwrap_or_else(|| {
        // Both candidates above are valid ids; this branch only satisfies the type.
        RequestId::parse("x").expect("literal is a valid request id")
    })
}

fn respond(reply: Reply) -> worker::Result<Response> {
    if let Some(raw) = reply.raw {
        let mut res = Response::from_body(raw.body)?.with_status(reply.status);
        let h = res.headers_mut();
        h.set("content-type", &raw.mime)?;
        h.set("content-length", &raw.length.to_string())?;
        // Read with a session or token: no shared cache may keep it, nor the browser's.
        h.set("cache-control", "private, no-store")?;
        h.set("x-content-type-options", "nosniff")?;
        if let Some(ms) = raw.page {
            h.set("content-security-policy", preview::CSP)?;
            h.set("x-robots-tag", "noindex")?;
            h.set("server-timing", &format!("render;dur={ms}"))?;
        } else {
            if !plumblog_model::media_types::inline(&raw.mime) {
                h.set("content-disposition", "attachment")?;
            }
            // Defence in depth: even if a browser renders the bytes as a document, it runs
            // sandboxed, with no scripts and an opaque origin.
            h.set("content-security-policy", "sandbox")?;
        }
        if let Some(c) = reply.cookie {
            h.set("set-cookie", &c)?;
        }
        return Ok(res);
    }
    let has_body = reply.body.is_some();
    let mut res = match reply.body {
        Some(b) => Response::ok(b)?.with_status(reply.status),
        None => Response::empty()?.with_status(reply.status),
    };
    let h = res.headers_mut();
    if has_body {
        h.set("content-type", "application/json; charset=utf-8")?;
    }
    // Answers depend on the cookie; never let a cache keep one.
    h.set("cache-control", "no-store")?;
    if let Some(c) = reply.cookie {
        h.set("set-cookie", &c)?;
    }
    if let Some(c) = reply.device_cookie {
        h.append("set-cookie", &c)?;
    }
    Ok(res)
}

pub(crate) fn error_reply(e: &Error) -> Reply {
    let mut out = vec![("error", body::Out::Str(e.code.as_str().to_owned()))];
    if let Some(f) = &e.field {
        out.push(("field", body::Out::Str(f.clone())));
    }
    for (name, raw) in e.extra.iter().flat_map(|x| x.iter()) {
        out.push((name, body::Out::Raw(raw.clone())));
    }
    for (name, n) in &e.numbers {
        out.push((name, body::Out::Int(*n)));
    }
    if let Some((name, pairs)) = e.pairs.as_deref() {
        let list: Vec<String> = pairs.iter().map(|[a, b]| format!("[{a},{b}]")).collect();
        out.push((name, body::Out::Raw(format!("[{}]", list.join(",")))));
    }
    if let Some(posts) = e.clash_posts.as_deref() {
        out.push(("clash_posts", body::Out::Raw(body::clash_posts(posts))));
    }
    Reply::json(status(e.code), body::object(&out))
}

/// Non-GET requests must come from this site's own pages: `Origin` equal to the configured site
/// origin, or the request's own one while none is configured (the `SameSite=Strict` cookie is
/// the first wall, this is the second).
fn check_origin(req: &Request, method: &Method, want: &str) -> Result<()> {
    if matches!(method, Method::Get | Method::Head) {
        return Ok(());
    }
    match req.headers().get("origin").ok().flatten() {
        Some(got) if got == want => Ok(()),
        Some(got) => Err(Error::new(
            ErrorCode::Forbidden,
            format!("csrf: Origin {got:?} is not {want:?}"),
        )),
        None => Err(Error::new(ErrorCode::Forbidden, "csrf: Origin missing")),
    }
}

/// Whether a body comes, refusing it unread when `Content-Length` is over `max` (413) or
/// missing on a body (411).
fn declared_length(req: &Request, max: usize) -> Result<bool> {
    match req.headers().get("content-length").ok().flatten() {
        Some(v) => {
            let n: usize = v.trim().parse().map_err(|_| {
                Error::new(ErrorCode::InvalidInput, format!("Content-Length {v:?}"))
            })?;
            if n > max {
                return Err(Error::new(
                    ErrorCode::BodyTooLarge,
                    format!("body of {n} bytes > {max}"),
                ));
            }
            Ok(true)
        }
        None if req.inner().body().is_some() => Err(Error::new(
            ErrorCode::LengthRequired,
            "body without Content-Length",
        )),
        None => Ok(false),
    }
}

/// The request body, refused before it is read when `Content-Length` says it is over `max`
/// (413), or when a body comes without one (chunked: its size is unknown until read, 411).
/// The runtime frames the body by `Content-Length`, so it cannot be longer; the length is
/// checked again after reading all the same.
async fn read_body(req: &mut Request, max: usize) -> Result<Vec<u8>> {
    let too_large = |n: usize| {
        Error::new(
            ErrorCode::BodyTooLarge,
            format!("body of {n} bytes > {max}"),
        )
    };
    if !declared_length(req, max)? {
        return Ok(Vec::new());
    }
    let bytes = req
        .bytes()
        .await
        .map_err(|e| Error::new(ErrorCode::InvalidInput, format!("body: {e}")))?;
    if bytes.len() > max {
        return Err(too_large(bytes.len()));
    }
    Ok(bytes)
}

/// One error line in the Worker log, with the request id: `error` for our failures (5xx),
/// `warn` for the client's.
fn log_error(rid: &RequestId, method: &str, what: &str, e: &Error) {
    let s = status(e.code);
    let line = format!("[{}] {method} {what} -> {s} {e}", rid.as_str());
    if s >= 500 {
        worker::console_error!("{line}");
    } else {
        worker::console_warn!("{line}");
    }
}

/// The known-device cookie as sent, if any (verified only where the site-wide cap reads it).
fn device_cookie(req: &Request) -> Option<String> {
    let header = req.headers().get("cookie").ok().flatten()?;
    device::from_cookie_header(&header).map(str::to_owned)
}

/// Handles one `/api/` or `/mcp` request. Never returns a non-JSON error for a failure of ours.
pub async fn handle(mut req: Request, env: &Env) -> worker::Result<Response> {
    let crypto = WebCrypto::new();
    let rid = request_id(&req, crypto.as_ref().ok());
    let method = req.method();
    let path = req.path();
    let is_mcp = path == mcp::PATH;
    if is_mcp && method != Method::Post {
        // Stateless and JSON only: no SSE stream to GET, no session to DELETE. There is no
        // "method not allowed" code; `/api/v1` answers a wrong method `api.not_found` too.
        let e = Error::new(ErrorCode::RouteNotFound, "mcp: POST only");
        log_error(&rid, method.as_ref(), &path, &e);
        let mut reply = mcp::error_reply(&e);
        reply.status = 405;
        let mut res = respond(reply)?;
        res.headers_mut().set("allow", "POST")?;
        return Ok(res);
    }
    // The gate's cookie (renewal, or clearing a dead session) goes out on errors too.
    let mut gate_cookie = None;
    let result = async {
        let crypto = crypto?;
        let request_origin = req
            .url()
            .map_err(|e| Error::new(ErrorCode::Internal, format!("request url: {e}")))?
            .origin()
            .ascii_serialization();
        let ctx = Ctx {
            store: store_for(&req, env)?,
            crypto,
            env: env.clone(),
            now: i64::try_from(worker::Date::now().as_millis())
                .map_err(|_| Error::new(ErrorCode::Internal, "clock out of range"))?,
            request_id: rid.clone(),
            ip: req.headers().get("cf-connecting-ip").ok().flatten(),
            request_origin,
            device: device_cookie(&req),
            write_day: std::cell::RefCell::default(),
            plan: std::cell::Cell::default(),
        };
        // A write's rows go to its caller's day after the answer, error or not.
        if is_mcp {
            return v1::settled(&ctx, mcp::handle(&ctx, &mut req)).await;
        }
        // A token request carries its credential explicitly, and with no CORS a cross-site
        // page cannot send an `Authorization` header; it also never uses the cookie.
        if !matches!(method, Method::Get | Method::Head) && !principal::has_authorization(&req) {
            let want = site::configured(&ctx)
                .await?
                .map_or_else(|| ctx.request_origin.clone(), |s| s.origin);
            check_origin(&req, &method, &want)?;
        }
        let max = body_cap(&ctx, &method, &path).await;
        let raw = v1::raw_body(&method, &path);
        let body = if matches!(method, Method::Get | Method::Head) {
            Vec::new()
        } else if raw {
            declared_length(&req, max)?;
            Vec::new()
        } else {
            read_body(&mut req, max).await?
        };
        let (principal, cookie) = principal::resolve(&ctx, &req).await?;
        gate_cookie = cookie;
        // The demo role reads everything and writes nothing: one check ahead of every route.
        demo::guard(principal.is_demo(), &method, &path)?;
        if path.starts_with(v1::PREFIX) {
            let call = v1_reply(&ctx, &principal, &method, &path, &mut req, (max, raw), body);
            return v1::settled(&ctx, call).await;
        }
        v1::settled(&ctx, route(&ctx, &principal, &method, &path, &body)).await
    }
    .await;
    let retry_after = result.as_ref().err().and_then(retry_after);
    let mut reply = match result {
        Ok(r) => r,
        Err(e) => {
            log_error(&rid, method.as_ref(), &path, &e);
            if is_mcp {
                mcp::error_reply(&e)
            } else {
                error_reply(&e)
            }
        }
    };
    // A handler that changed the session (sign-in, sign-out, rotation) decides the cookie.
    if reply.cookie.is_none() {
        reply.cookie = gate_cookie;
    }
    let unauthenticated = reply.status == 401;
    let mut res = respond(reply)?;
    // RFC 6750 names the scheme. No `resource_metadata`: there is no OAuth server, only a
    // token the owner pastes into the client.
    if is_mcp && unauthenticated {
        res.headers_mut().set("www-authenticate", "Bearer")?;
    }
    if let Some(secs) = retry_after {
        res.headers_mut().set("retry-after", &secs.to_string())?;
    }
    // The update probe names the version that answered, error or not: a 5xx from the new
    // version fails the run (decision 2026-12-07-admin-update).
    if path == v1::update::PROBE_PATH
        && let Some(id) = crate::version_id(env)
    {
        res.headers_mut().set(crate::VERSION_HEADER, &id)?;
    }
    Ok(res)
}

async fn route(
    ctx: &Ctx,
    p: &Principal,
    method: &Method,
    path: &str,
    body: &[u8],
) -> Result<Reply> {
    if let Principal::Token { name, .. } = p
        && path.starts_with(AUTH_PREFIX)
    {
        return Err(Error::new(
            ErrorCode::Forbidden,
            format!("API token {name:?} on {path}: /api/auth/ is session only"),
        ));
    }
    // A new non-GET route here goes in writes::OTHER (the write table in docs/ARCHITECTURE.md).
    // A signed-in session mints tokens and passkey challenges at no cost, so a stolen one could
    // add them without bound (#235): counted like an /api/v1 write, before any input check.
    if counted_auth_write(method, path) {
        v1::write_limit(ctx, p).await?;
    }
    match (method, path) {
        (Method::Post, preview::PATH) => preview::handle(ctx, p, body).await,
        (Method::Get, "/api/auth/params") => auth::params(ctx).await,
        (Method::Get, "/api/auth/me") => auth::me(ctx, p).await,
        (Method::Patch, "/api/auth/me") => auth::update_me(ctx, p, body).await,
        (Method::Post, "/api/auth/setup") => auth::setup(ctx, p, body).await,
        (Method::Post, "/api/auth/reset") => auth::redeem_reset(ctx, p, body).await,
        (Method::Post, "/api/auth/login") => auth::login(ctx, p, body).await,
        (Method::Post, "/api/auth/logout") => auth::logout(ctx, p).await,
        (Method::Post, auth::LOGOUT_OTHERS) => auth::logout_others(ctx, p).await,
        (Method::Post, "/api/auth/invite/accept") => auth::accept_invite(ctx, p, body).await,
        (Method::Post, "/api/auth/password") => auth::change_password(ctx, p, body).await,
        (Method::Post, "/api/auth/passkey/register/options") => {
            passkey::register_options(ctx, p, body).await
        }
        (Method::Post, "/api/auth/passkey/register/verify") => {
            passkey::register_verify(ctx, p, body).await
        }
        (Method::Post, "/api/auth/passkey/login/options") => {
            passkey::login_options(ctx, body).await
        }
        (Method::Post, "/api/auth/passkey/login/verify") => {
            passkey::login_verify(ctx, p, body).await
        }
        (Method::Get, "/api/auth/passkey") => passkey::list(ctx, p).await,
        (Method::Delete, _) if path.starts_with(passkey::ITEM_PREFIX) => {
            passkey::delete(ctx, p, &path[passkey::ITEM_PREFIX.len()..], body).await
        }
        (Method::Get, tokens::COLLECTION) => tokens::list(ctx, p).await,
        (Method::Post, tokens::COLLECTION) => tokens::create(ctx, p, body).await,
        (Method::Delete, _) if path.starts_with(tokens::ITEM_PREFIX) => {
            tokens::revoke(ctx, p, &path[tokens::ITEM_PREFIX.len()..]).await
        }
        (Method::Get, PROBE_OWNER) if probe_enabled(&ctx.env) => {
            p.require(plumblog_model::Permission::ManageSettings)?;
            Ok(Reply::empty())
        }
        (Method::Get, PROBE_READ) if probe_enabled(&ctx.env) => {
            let user = p.require_read()?;
            Ok(Reply::json(
                200,
                body::object(&[("user", body::Out::Int(user.id.0))]),
            ))
        }
        (Method::Post, PROBE_WRITER) if probe_enabled(&ctx.env) => {
            p.require(plumblog_model::Permission::WritePost)?;
            // Stands in for a content write, so tests can see how writes are attributed.
            ctx.syslog(p.event(ctx, EventKind::ContentChanged).subject("probe"))
                .await;
            Ok(Reply::empty())
        }
        _ => Err(Error::new(
            ErrorCode::RouteNotFound,
            format!("no route {} {path}", method.as_ref()),
        )),
    }
}

/// The session-only writes under the /api/v1 write counter, both passkey steps included: verify
/// needs a fresh challenge, but the same stolen session can make those, and own profile edits
/// (`PATCH /api/auth/me`, a write like any other). Not revoking a token (it must work when a
/// runaway token used up its user's day, and writes once per token, which was counted), nor
/// ending sessions (sign-out must always work; repeating it deletes nothing more).
fn counted_auth_write(method: &Method, path: &str) -> bool {
    matches!(
        (method, path),
        (
            Method::Post,
            tokens::COLLECTION
                | "/api/auth/passkey/register/options"
                | "/api/auth/passkey/register/verify"
        ) | (Method::Patch, "/api/auth/me")
    )
}

/// Session-only routes: account, sign-in and token management.
const AUTH_PREFIX: &str = "/api/auth/";

/// Test builds only: routes for permission tests (owner, any signed-in reader, writer write).
/// Same two locks as `/__contract`: the cargo feature and the variable only
/// tools/wrangler.dev.toml sets.
const PROBE_OWNER: &str = "/api/__probe/owner";
const PROBE_READ: &str = "/api/__probe/read";
const PROBE_WRITER: &str = "/api/__probe/writer";

#[cfg(feature = "contract-tests")]
fn probe_enabled(env: &Env) -> bool {
    env.var("PLUMBLOG_CONTRACT_TESTS")
        .map(|v| v.to_string())
        .ok()
        .as_deref()
        == Some("wipe-db")
}

#[cfg(not(feature = "contract-tests"))]
fn probe_enabled(_env: &Env) -> bool {
    false
}

fn store_for(req: &Request, env: &Env) -> Result<D1Store> {
    #[allow(unused_mut)]
    let mut store = D1Store::new(
        env.d1("DB")
            .map_err(|e| Error::new(ErrorCode::Internal, format!("D1 binding: {e}")))?,
    );
    // Test builds only, behind the two locks of `/__contract` (the cargo feature and the
    // variable only tools/wrangler.dev.toml sets): `x-test-d1-daily-limit: read|write`
    // fakes D1's daily-limit refusal for that request.
    #[cfg(feature = "contract-tests")]
    if env
        .var("PLUMBLOG_CONTRACT_TESTS")
        .is_ok_and(|v| v.to_string() == "wipe-db")
    {
        store.fake_daily_limit = match req
            .headers()
            .get("x-test-d1-daily-limit")
            .ok()
            .flatten()
            .as_deref()
        {
            Some("read") => Some("read"),
            Some("write") => Some("write"),
            _ => None,
        };
    }
    #[cfg(not(feature = "contract-tests"))]
    let _ = req;
    Ok(store)
}

#[cfg(test)]
mod wait_tests {
    use super::wait_until;

    #[test]
    fn retry_after_counts_up_to_the_reset_and_stays_in_a_day() {
        const DAY: i64 = 86_400_000;
        assert_eq!(
            wait_until(DAY, DAY - 1),
            1,
            "one ms before midnight waits one second"
        );
        assert_eq!(wait_until(DAY, DAY - 1_000), 1);
        assert_eq!(wait_until(DAY, DAY - 1_001), 2);
        assert_eq!(wait_until(DAY, 0), 86_400);
        assert_eq!(wait_until(DAY, DAY), 1, "never zero");
        assert_eq!(wait_until(2 * DAY, 0), 86_400, "never over a day");
    }
}
