//! `POST /<slug>/comments` (and `/<lang>/<slug>/comments`): a reader's comment form (docs/ARCHITECTURE.md, Reader site).
//!
//! Order, cheapest refusal first, and nothing written before the gate has passed: method and
//! form shape (64 KB cap) -> token shape (no D1 read or fetch before it) -> post exists, published, comments open -> name and body limits ->
//! [`CommentGate::precheck`] (read-only per-IP cap) -> [`CommentGate::verify`] (Turnstile) ->
//! [`CommentGate::record`] (count the attempt) -> insert as
//! pending -> one `comment.created` system log entry (ids only) -> 303 to
//! `<post>?comment=pending#comments`. Every refusal is a 303 to
//! `<post>?comment=error&code=<stable code>#comments`: the reader's input is never echoed.

use crate::api::{Ctx, limit, site};
use crate::d1::D1Store;
use crate::keys;
use crate::pages::{comment_target, core_text, routes};
use crate::webcrypto::WebCrypto;
use plumblog_model::{Error, ErrorCode, RequestId, Result as CoreResult};
use plumblog_store::comment;
use plumblog_syslog::{Scope, request_id};
use worker::{Env, Request, Response, Result, console_error, console_log, js_sys};

/// Largest form body read, in bytes. A full comment of 5,000 non-ASCII characters
/// percent-encodes to about 45 KB (3 UTF-8 bytes, 9 encoded each), plus the name and token;
/// anything bigger is refused before it is read.
pub const MAX_FORM_BYTES: usize = 64 * 1024;
/// The form field Turnstile adds inside the form.
const TOKEN_FIELD: &str = "cf-turnstile-response";
/// Longest Turnstile response token: Cloudflare's server-side validation docs give 2048
/// characters as the maximum.
const MAX_TOKEN_LEN: usize = 2048;

/// Whether `token` could be a Turnstile response at all: non-empty, at most [`MAX_TOKEN_LEN`],
/// visible ASCII only (0x21..=0x7E). Deliberately loose (no guessed alphabet), so a real token
/// is never refused; it only stops garbage before any D1 read or siteverify fetch (#236).
fn token_well_shaped(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_LEN
        && token.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

/// Turnstile checks one address may cause per [`CHECKS_WINDOW_MS`] in one isolate. Valid or
/// not, every token sent to siteverify counts, so a flood of fake tokens costs at most this
/// many outbound calls per address; then it is refused before the call. Far above what people
/// need (5 comments per 10 min, `limit::COMMENTS_PER_WINDOW`, plus typos), even several
/// readers behind one shared address.
pub const CHECKS_PER_WINDOW: u32 = 20;
/// The window of [`CHECKS_PER_WINDOW`]: as long as the comment window.
pub const CHECKS_WINDOW_MS: i64 = limit::COMMENTS_WINDOW_MS;
/// Addresses the counter remembers; past it, ended windows go first, then everything (a
/// flood from that many addresses gets a fresh count, the cap on memory wins).
const CHECKS_KEYS: usize = 4_096;

/// Counts of siteverify calls per address prefix, in this isolate's memory: no D1 read or
/// write, so a flood still writes nothing (the rule the comment tests pin). Per isolate and
/// approximate (another data centre or a recycled isolate starts at 0); a flood from one
/// address mostly reaches the same one, and what it can no longer do is make one outbound
/// call per request without end.
#[derive(Default)]
struct CheckCounts(std::collections::HashMap<String, (i64, u32)>);

impl CheckCounts {
    /// Whether `key` may cause one more check at `now`; counts it when so.
    fn take(&mut self, key: &str, now: i64) -> bool {
        if self.0.len() >= CHECKS_KEYS && !self.0.contains_key(key) {
            self.0
                .retain(|_, (start, _)| *start + CHECKS_WINDOW_MS > now);
            if self.0.len() >= CHECKS_KEYS {
                self.0.clear();
            }
        }
        let entry = self.0.entry(key.to_owned()).or_insert((now, 0));
        if entry.0 + CHECKS_WINDOW_MS <= now {
            *entry = (now, 0);
        }
        if entry.1 >= CHECKS_PER_WINDOW {
            return false;
        }
        entry.1 += 1;
        true
    }
}

thread_local! {
    static CHECKS: std::cell::RefCell<CheckCounts> = std::cell::RefCell::default();
}

/// [`CheckCounts::take`] for the sender's address prefix (IPv4 /32, IPv6 /64); a request
/// with no usable address is not counted here (the D1 limiter logs that case).
fn take_check(remote_ip: Option<&str>, now: i64) -> bool {
    let Some(Ok(key)) = remote_ip.map(plumblog_auth::ratelimit::ip_key) else {
        return true;
    };
    CHECKS.with(|c| c.borrow_mut().take(&key, now))
}

/// What stands between a form post and the database, in call order: `precheck` refuses an
/// address already at its cap from one read; `verify` proves a person sent it (Turnstile);
/// `record` counts the attempt. Only a valid token is ever counted, so a flood without
/// tokens writes nothing. All run before any
/// write, so spam that fails costs no D1 write. Errors carry `comments.unavailable`,
/// `comments.check_failed` or `comments.rate_limited`.
// Workers are single-threaded, so futures need not be `Send` (see auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait CommentGate {
    async fn verify(&self, token: &str, remote_ip: Option<&str>) -> CoreResult<()>;
    async fn precheck(&self, remote_ip: Option<&str>) -> CoreResult<()>;
    async fn record(&self, remote_ip: Option<&str>) -> CoreResult<()>;
}

/// The gate while Turnstile is not set up (no site key or no `TURNSTILE_SECRET`): refuses
/// everything, so no comment can be stored on a site without spam checks.
pub struct Unconfigured;

#[expect(
    clippy::unused_async_trait_impl,
    reason = "stands in for the async Turnstile and limiter gate"
)]
impl CommentGate for Unconfigured {
    async fn verify(&self, _token: &str, _remote_ip: Option<&str>) -> CoreResult<()> {
        Err(unavailable())
    }
    async fn precheck(&self, _remote_ip: Option<&str>) -> CoreResult<()> {
        Err(unavailable())
    }
    async fn record(&self, _remote_ip: Option<&str>) -> CoreResult<()> {
        Err(unavailable())
    }
}

fn unavailable() -> Error {
    Error::new(
        ErrorCode::CommentsUnavailable,
        "no spam check configured (Turnstile, rate limit)",
    )
}

/// The production gate when Turnstile is set up: limit read, siteverify, limit write.
/// Reuses sign-in's Turnstile call and limiter store (`api::limit`).
struct Turnstile {
    ctx: Ctx,
    secret: String,
}

impl CommentGate for Turnstile {
    async fn verify(&self, token: &str, remote_ip: Option<&str>) -> CoreResult<()> {
        let failed = || Error::new(ErrorCode::CommentCheckFailed, "turnstile refused the token");
        if token.is_empty() {
            return Err(Error::new(ErrorCode::CommentCheckFailed, "no token"));
        }
        let now = i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX);
        if !take_check(remote_ip, now) {
            // The Worker log only: a system log entry would turn the flood into D1 writes.
            console_log!(
                "[{}] comments: {CHECKS_PER_WINDOW} checks from this address in the window; \
                 refused before siteverify",
                self.ctx.request_id.as_str()
            );
            return Err(Error::new(
                ErrorCode::CommentRateLimited,
                "too many spam checks from this address",
            ));
        }
        // Never fail open: a siteverify error (network, status, bad answer) refuses the
        // comment, with the detail in the Worker log for the next agent.
        match limit::turnstile_ok(&self.ctx, &self.secret, token, remote_ip).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(failed()),
            Err(e) => {
                console_error!(
                    "[{}] comments: siteverify error, comment refused: {} {}",
                    self.ctx.request_id.as_str(),
                    e.code.as_str(),
                    e.detail
                );
                // Our own setup problem is not the reader's failed check.
                let code = if e.code == ErrorCode::OriginMissing {
                    ErrorCode::CommentsUnavailable
                } else {
                    ErrorCode::CommentCheckFailed
                };
                Err(Error::new(code, e.detail))
            }
        }
    }

    async fn precheck(&self, _remote_ip: Option<&str>) -> CoreResult<()> {
        // The address comes from the context (hashed there); a limiter failure refuses too.
        self.limiter(limit::comment_precheck(&self.ctx).await)
    }

    async fn record(&self, _remote_ip: Option<&str>) -> CoreResult<()> {
        self.limiter(limit::comment_record(&self.ctx).await)
    }
}

impl Turnstile {
    fn limiter(&self, r: CoreResult<()>) -> CoreResult<()> {
        r.inspect_err(|e| {
            if e.code != ErrorCode::CommentRateLimited {
                console_error!(
                    "[{}] comments: limiter error, comment refused: {} {}",
                    self.ctx.request_id.as_str(),
                    e.code.as_str(),
                    e.detail
                );
            }
        })
    }
}

/// The gate a request gets.
enum Gate {
    Unconfigured(Unconfigured),
    Turnstile(Turnstile),
}

impl CommentGate for Gate {
    async fn verify(&self, token: &str, remote_ip: Option<&str>) -> CoreResult<()> {
        match self {
            Self::Unconfigured(g) => g.verify(token, remote_ip).await,
            Self::Turnstile(g) => g.verify(token, remote_ip).await,
        }
    }
    async fn precheck(&self, remote_ip: Option<&str>) -> CoreResult<()> {
        match self {
            Self::Unconfigured(g) => g.precheck(remote_ip).await,
            Self::Turnstile(g) => g.precheck(remote_ip).await,
        }
    }
    async fn record(&self, remote_ip: Option<&str>) -> CoreResult<()> {
        match self {
            Self::Unconfigured(g) => g.record(remote_ip).await,
            Self::Turnstile(g) => g.record(remote_ip).await,
        }
    }
}

/// A sign-in-style context for the shared Turnstile and limiter code.
fn context(env: &Env, req: &Request, request_id: RequestId) -> Option<Ctx> {
    let (Ok(crypto), Ok(db)) = (WebCrypto::new(), env.d1("DB")) else {
        console_error!(
            "[{}] comments: no WebCrypto or D1 binding",
            request_id.as_str()
        );
        return None;
    };
    Some(Ctx {
        store: D1Store::new(db),
        crypto,
        env: env.clone(),
        now: i64::try_from(worker::Date::now().as_millis()).unwrap_or(0),
        request_id,
        ip: req.headers().get("cf-connecting-ip").ok().flatten(),
        request_origin: String::new(),
        device: None,
        write_day: std::cell::RefCell::default(),
        plan: std::cell::Cell::default(),
    })
}

/// Turnstile when the site key and the site origin are settings and `TURNSTILE_SECRET` is
/// set; anything missing (logged: half a setup) or an unreadable setting gives the refusing
/// gate. The page shows the widget on settings alone (`pages::db`), so a page may carry a
/// widget while this answers `comments.unavailable`; that is accurate.
async fn gate(env: &Env, req: &Request, scope: &Scope) -> Gate {
    let Some(ctx) = context(env, req, scope.request_id().clone()) else {
        return Gate::Unconfigured(Unconfigured);
    };
    let secret = match limit::turnstile_secret(&ctx).await {
        Ok(Some(secret)) => secret,
        Ok(None) => return Gate::Unconfigured(Unconfigured),
        Err(e) => {
            console_error!("{} comments: settings read failed: {e}", scope.log_prefix());
            return Gate::Unconfigured(Unconfigured);
        }
    };
    match site::configured(&ctx).await {
        Ok(Some(_)) => Gate::Turnstile(Turnstile { ctx, secret }),
        Ok(None) => {
            console_error!(
                "{} comments: Turnstile is set up but the site origin is not; comments unavailable",
                scope.log_prefix()
            );
            Gate::Unconfigured(Unconfigured)
        }
        Err(e) => {
            console_error!("{} comments: origin setting: {e}", scope.log_prefix());
            Gate::Unconfigured(Unconfigured)
        }
    }
}

/// Handles a form post to `/<slug>/comments` or `/<lang>/<slug>/comments`.
pub async fn handle(
    req: &mut Request,
    env: &Env,
    lang: Option<&str>,
    slug: &str,
) -> Result<Response> {
    let scope = Scope::new(
        request_id(req.headers().get("cf-ray")?.as_deref(), random_id),
        None,
    );
    let origin = req.url()?.origin().ascii_serialization();
    let page = lang.map_or_else(
        || routes::post(slug),
        |l| format!("/{l}{}", routes::post(slug)),
    );
    let post_url = format!("{origin}{page}");
    let store = match env.d1("DB") {
        Ok(d) => D1Store::new(d),
        Err(e) => {
            console_error!("{} comments: no D1 binding DB: {e}", scope.log_prefix());
            return redirect(&post_url, Err(unavailable().code));
        }
    };
    // Test builds log this request's D1 calls, so a worker-test can hold a refused post to 0.
    #[cfg(feature = "contract-tests")]
    let calls_before = crate::subrequests::total();
    let res = match accept(req, env, &store, &scope, lang, slug).await {
        Accept::Stored => redirect(&post_url, Ok(())),
        Accept::NoPost => {
            // A form for something that is not a public post (stale page, a static page).
            console_log!("{} comments.no_post slug={slug}", scope.log_prefix());
            Ok(Response::error(core_text("en", keys::PAGE_NOT_FOUND), 404)?)
        }
        Accept::Refused(e) => {
            // Worker log only: refusals are not system log events (one write per event,
            // never per spam attempt).
            console_log!(
                "{} comments.refused slug={slug} code={} detail={}",
                scope.log_prefix(),
                e.code.as_str(),
                e.detail
            );
            redirect(&post_url, Err(e.code))
        }
    };
    #[cfg(feature = "contract-tests")]
    console_log!(
        "{} comments.subrequests counted={}",
        scope.log_prefix(),
        crate::subrequests::total().wrapping_sub(calls_before)
    );
    res
}

enum Accept {
    Stored,
    NoPost,
    Refused(Error),
}

async fn accept(
    req: &mut Request,
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    lang: Option<&str>,
    slug: &str,
) -> Accept {
    let form = match read_form(req).await {
        Ok(f) => f,
        Err(e) => return Accept::Refused(e),
    };
    // Before the post lookup: a token no browser could send costs no D1 read and no fetch.
    // Refused as a failed check; the log line has the length only, never the token.
    if !token_well_shaped(&form.token) {
        let detail = format!("malformed token ({} bytes)", form.token.len());
        return Accept::Refused(Error::new(ErrorCode::CommentCheckFailed, detail));
    }
    let post = match comment_target(store, lang, slug).await {
        Ok(Some((id, true))) => id,
        Ok(Some((_, false))) => {
            return Accept::Refused(Error::new(ErrorCode::CommentsClosed, "closed"));
        }
        Ok(None) => return Accept::NoPost,
        Err(e) => {
            console_error!("{} comments: post lookup failed: {e}", scope.log_prefix());
            return Accept::Refused(Error::new(ErrorCode::CommentsUnavailable, e));
        }
    };
    let checked = match comment::check(&form.name, &form.body) {
        Ok(c) => c,
        Err(e) => return Accept::Refused(e),
    };
    // Built only now: a bad form or a missing post costs no settings read.
    let gate = gate(env, req, scope).await;
    let ip = form.remote_ip.as_deref();
    // An address at its cap is refused by one read, with no siteverify call. Then the token
    // is checked, and only a valid one is counted: a flood without tokens writes nothing.
    if let Err(e) = gate.precheck(ip).await {
        return Accept::Refused(e);
    }
    if let Err(e) = gate.verify(&form.token, ip).await {
        return Accept::Refused(e);
    }
    if let Err(e) = gate.record(ip).await {
        return Accept::Refused(e);
    }
    let now = worker::Date::now().as_millis();
    let report = |m: &str| console_error!("{m}");
    match comment::submit(store, scope, post, checked, now, report).await {
        Ok(_) => Accept::Stored,
        Err(e) => {
            console_error!("{} comments: insert failed: {e}", scope.log_prefix());
            Accept::Refused(Error::new(ErrorCode::CommentsUnavailable, e.to_string()))
        }
    }
}

struct Form {
    name: String,
    body: String,
    token: String,
    remote_ip: Option<String>,
}

async fn read_form(req: &mut Request) -> CoreResult<Form> {
    let bad = |detail: &str| Error::new(ErrorCode::CommentForm, detail);
    let header = |name: &str| req.headers().get(name).ok().flatten();
    let is_form = header("content-type").is_some_and(|t| {
        t.split(';').next().is_some_and(|m| {
            m.trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        })
    });
    if !is_form {
        return Err(bad("content type"));
    }
    // Browsers always send a length for a urlencoded form; requiring it means an oversized
    // body is refused before a byte of it is read.
    let len = header("content-length").and_then(|l| l.trim().parse::<usize>().ok());
    if len.is_none_or(|l| l > MAX_FORM_BYTES) {
        return Err(bad("content length missing or over the cap"));
    }
    let remote_ip = header("cf-connecting-ip");
    let bytes = req.bytes().await.map_err(|e| bad(&e.to_string()))?;
    if bytes.len() > MAX_FORM_BYTES {
        return Err(bad("body over the cap"));
    }
    let mut form = Form {
        name: String::new(),
        body: String::new(),
        token: String::new(),
        remote_ip,
    };
    let (mut name, mut body, mut token) = (false, false, false);
    // The first value of each field wins; repeated fields cannot smuggle a second value.
    for (k, v) in worker::url::form_urlencoded::parse(&bytes) {
        match k.as_ref() {
            "name" if !name => (form.name, name) = (v.into_owned(), true),
            "body" if !body => (form.body, body) = (v.into_owned(), true),
            TOKEN_FIELD if !token => (form.token, token) = (v.into_owned(), true),
            _ => {}
        }
    }
    Ok(form)
}

/// 303 to the post: `?comment=pending`, or `?comment=error&code=<code>`. Only fixed strings
/// go into the URL.
fn redirect(post_url: &str, outcome: std::result::Result<(), ErrorCode>) -> Result<Response> {
    let to = match outcome {
        Ok(()) => format!("{post_url}?comment=pending#comments"),
        Err(code) => format!("{post_url}?comment=error&code={}#comments", code.as_str()),
    };
    Response::redirect_with_status(worker::Url::parse(&to)?, 303)
}

/// A request id when there is no `cf-ray` (local runs). It only links log lines to the
/// admin entry, so `Math.random` is enough.
fn random_id() -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a random float in [0, 1) scaled into u64 range"
    )]
    let n = (js_sys::Math::random() * 1e15) as u64;
    format!("req-{n:x}")
}

#[cfg(test)]
mod tests {
    use super::{
        CHECKS_KEYS, CHECKS_PER_WINDOW, CHECKS_WINDOW_MS, CheckCounts, MAX_TOKEN_LEN,
        token_well_shaped,
    };

    #[test]
    fn checks_per_address_stop_at_the_cap_until_the_window_ends() {
        let mut c = CheckCounts::default();
        for _ in 0..CHECKS_PER_WINDOW {
            assert!(c.take("ip:203.0.113.7", 1_000));
        }
        assert!(!c.take("ip:203.0.113.7", 1_000), "one past the cap");
        assert!(!c.take("ip:203.0.113.7", 1_000 + CHECKS_WINDOW_MS - 1));
        assert!(
            c.take("ip:203.0.113.8", 1_000),
            "another address has its own count"
        );
        assert!(
            c.take("ip:203.0.113.7", 1_000 + CHECKS_WINDOW_MS),
            "a new window"
        );
    }

    #[test]
    fn check_counts_stay_bounded() {
        let mut c = CheckCounts::default();
        for i in 0..CHECKS_KEYS * 3 {
            assert!(c.take(&format!("ip:{i}"), 5));
        }
        assert!(c.0.len() <= CHECKS_KEYS, "{}", c.0.len());
    }

    #[test]
    fn token_shape_accepts_anything_a_real_token_could_be() {
        // Cloudflare's documented dummy token (test site keys) and the full visible-ASCII set.
        assert!(token_well_shaped("XXXX.DUMMY.TOKEN.XXXX"));
        let visible: String = (0x21u8..=0x7E).map(char::from).collect();
        assert!(token_well_shaped(&visible));
        assert!(token_well_shaped(&"a".repeat(MAX_TOKEN_LEN)));
    }

    #[test]
    fn token_shape_refuses_garbage() {
        assert_eq!(MAX_TOKEN_LEN, 2048);
        assert!(!token_well_shaped(""));
        assert!(!token_well_shaped(&"a".repeat(MAX_TOKEN_LEN + 1)));
        for bad in [
            "a b",
            "a\nb",
            "a\tb",
            "a\rb",
            "a\u{0}b",
            "a\u{7f}b",
            "p\u{e4}sst",
            "a\u{a0}b",
        ] {
            assert!(!token_well_shaped(bad), "{bad:?}");
        }
    }
}
