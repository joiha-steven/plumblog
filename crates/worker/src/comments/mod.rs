//! `POST /<slug>/comments` (and `/<lang>/<slug>/comments`): a reader's comment form (docs/ARCHITECTURE.md, Reader site).
//!
//! Order, cheapest refusal first, and nothing written before the gate has passed: method and
//! form shape (64 KB cap) -> token shape (no D1 read or fetch before it; not for the author's
//! own edit or delete, which carry none) -> post exists, published, comments open -> name and body limits ->
//! [`CommentGate::precheck`] (read-only per-IP cap) -> [`CommentGate::verify`] (Turnstile; not for
//! edit and delete) ->
//! [`CommentGate::record`] (count the attempt) -> insert as
//! pending -> one `comment.created` system log entry (ids only) -> 303 to
//! `<post>?comment=pending#comments`. Every refusal is a 303 to
//! `<post>?comment=error&code=<stable code>#comments`: the reader's input is never echoed.

pub(crate) mod browser_sql;
pub(crate) mod events;
mod links;
pub(crate) mod notice_sql;
#[cfg(test)]
mod origin_tests;
mod own;
#[cfg(test)]
pub(crate) mod plan_tests;
pub(crate) mod plugin_reads;
mod rate;
pub(crate) mod reply_mail;
#[cfg(test)]
mod reply_mail_tests;
pub(crate) mod subscribe;
mod target;
#[cfg(test)]
mod target_tests;
pub(crate) mod thread_sql;

pub(crate) use links::{handle as subscription_link, kind_of as subscription_kind};
pub(crate) use own::{mine, preview};
pub(crate) use target::comment_target;

use crate::api::{Ctx, limit, site};
use crate::d1::D1Store;
use crate::keys;
use crate::pages::{core_text, routes};
use crate::webcrypto::WebCrypto;
use plumblog_auth::Crypto;
use plumblog_comments::{CHECKS_PER_WINDOW, CheckCounts, token_well_shaped, trust};
use plumblog_model::{CommentId, Error, ErrorCode, RequestId, Result as CoreResult};
use plumblog_store::comment;
use plumblog_syslog::{Scope, request_id};
use worker::{Env, Request, Response, Result, console_error, console_log, js_sys};

/// Largest form body read, in bytes. A full comment of 5,000 non-ASCII characters
/// percent-encodes to about 45 KB (3 UTF-8 bytes, 9 encoded each), plus the name and token;
/// anything bigger is refused before it is read.
pub const MAX_FORM_BYTES: usize = 64 * 1024;
/// The form field Turnstile adds inside the form.
const TOKEN_FIELD: &str = "cf-turnstile-response";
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
        self.limiter(rate::comment_precheck(&self.ctx).await)
    }

    async fn record(&self, _remote_ip: Option<&str>) -> CoreResult<()> {
        self.limiter(rate::comment_record(&self.ctx).await)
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
            return redirect(&post_url, Err(unavailable().code), None);
        }
    };
    // Test builds log this request's D1 calls, so a worker-test can hold a refused post to 0.
    #[cfg(feature = "contract-tests")]
    let calls_before = crate::subrequests::total();
    // The comments script asks for JSON (it cannot read a redirect); a plain form gets the 303.
    let json = req
        .headers()
        .get("accept")
        .ok()
        .flatten()
        .is_some_and(|a| a.contains("application/json"));
    let res = match accept(req, env, &store, &scope, lang, slug).await {
        Accept::Stored(done, cookie) if json => answer(Ok(done.word()), cookie.as_deref()),
        Accept::Refused(e) if json => answer(Err(e.code), None),
        Accept::RefusedKeyed(e, cookie) if json => answer(Err(e.code), Some(&cookie)),
        Accept::Stored(done, cookie) => redirect(&post_url, Ok(done.word()), cookie.as_deref()),
        Accept::NoPost => {
            // A form for something that is not a public post (stale page, a static page).
            console_log!("{} comments.no_post slug={slug}", scope.log_prefix());
            Ok(Response::error(core_text("en", keys::PAGE_NOT_FOUND), 404)?)
        }
        Accept::Refused(e) => refused(&scope, slug, &post_url, &e, None),
        Accept::RefusedKeyed(e, cookie) => refused(&scope, slug, &post_url, &e, Some(&cookie)),
    };
    #[cfg(feature = "contract-tests")]
    console_log!(
        "{} comments.subrequests counted={}",
        scope.log_prefix(),
        crate::subrequests::total().wrapping_sub(calls_before)
    );
    res
}

/// What a form did, as the `?comment=` word the page shows (a fixed whitelist) and the browser
/// key to set when it had none.
enum Done {
    /// Stored, waiting for moderation (a new browser, or a blocked one: the answer is the
    /// same, so a spammer is not tipped off).
    Pending,
    /// Stored and shown at once (a trusted browser).
    Posted,
    /// As `Pending` and `Posted`, but the ticked reply emails could not be kept right now
    /// (`subscribe::after_post`).
    PendingNoSub,
    PostedNoSub,
    Edited,
    Deleted,
    /// The browser's key was removed.
    Forgotten,
}

impl Done {
    fn word(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Posted => "posted",
            Self::PendingNoSub => "pending_nosub",
            Self::PostedNoSub => "posted_nosub",
            Self::Edited => "edited",
            Self::Deleted => "deleted",
            Self::Forgotten => "forgotten",
        }
    }
}

/// A refusal: logged to the Worker log only (refusals are not system log events: one write per
/// event, never per spam attempt), then a 303 with the error code.
fn refused(
    scope: &Scope,
    slug: &str,
    post_url: &str,
    e: &Error,
    cookie: Option<&str>,
) -> Result<Response> {
    console_log!(
        "{} comments.refused slug={slug} code={} detail={}",
        scope.log_prefix(),
        e.code.as_str(),
        e.detail
    );
    redirect(post_url, Err(e.code), cookie)
}

enum Accept {
    /// `Some` cookie: a `Set-Cookie` value for the response.
    Stored(Done, Option<String>),
    NoPost,
    Refused(Error),
    /// Refused after the browser was given a key: the key is still set, so a retry is the same
    /// browser and not a new one.
    RefusedKeyed(Error, String),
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
    // Only the four known actions: anything else would otherwise be read as a new comment.
    if !matches!(
        form.action.as_str(),
        "" | "post" | "edit" | "delete" | "forget"
    ) {
        return Accept::Refused(Error::new(ErrorCode::CommentForm, "unknown action"));
    }
    // Edit, delete and forget carry no Turnstile token, so the request itself must come from
    // this site: `SameSite=Lax` still lets a sibling subdomain post with the cookie.
    if form.action != "post" && !form.action.is_empty() && !same_origin(req) {
        let detail = "cross-site or unmarked request".to_owned();
        return Accept::Refused(Error::new(ErrorCode::Forbidden, detail));
    }
    // Forgetting a browser needs no D1 and no check: it only drops the cookie.
    if form.action == "forget" {
        return Accept::Stored(Done::Forgotten, Some(trust::clear_cookie()));
    }
    let own = matches!(form.action.as_str(), "edit" | "delete");
    // Before the post lookup: a token no browser could send costs no D1 read and no fetch.
    // Refused as a failed check; the log line has the length only, never the token. Edit and
    // delete carry none: see the check below.
    if !own && !token_well_shaped(&form.token) {
        let detail = format!("malformed token ({} bytes)", form.token.len());
        return Accept::Refused(Error::new(ErrorCode::CommentCheckFailed, detail));
    }
    // A ticked reply box with a bad address: refused before any D1 read, nothing stored.
    if !own && let Err(e) = subscribe::check(form.subscribe, &form.sub_email) {
        return Accept::Refused(e);
    }
    if own && (form.key.is_none() || form.target.is_none()) {
        return Accept::Refused(Error::new(ErrorCode::Forbidden, "no key or no comment"));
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
    let checked = if own {
        None
    } else {
        match comment::check(&form.name, &form.body) {
            Ok(c) => Some(c),
            Err(e) => return Accept::Refused(e),
        }
    };
    // Edit and delete: the key must be a real browser that wrote this comment before anything
    // is counted. A junk key (or another browser's comment) gets a cheap refusal that writes
    // no limiter row: with no Turnstile in front, counting it would let a flood fill the table.
    if own && let Some(refused) = unowned(store, &form).await {
        return Accept::Refused(refused);
    }
    // Built only now: a bad form or a missing post costs no settings read.
    let gate = gate(env, req, scope).await;
    let ip = form.remote_ip.as_deref();
    // An address at its cap is refused by one read, with no siteverify call. Then the token
    // is checked, and only a valid one is counted: a flood without tokens writes nothing.
    // Edits and deletes pass the same limiter (not Turnstile), but only once the key matched
    // a comment of that browser (see `unowned`): a junk key never reaches `record`.
    if let Err(e) = gate.precheck(ip).await {
        return Accept::Refused(e);
    }
    // No Turnstile for the author's own edit or delete: the key is an HttpOnly `__Host-`
    // SameSite cookie tied to that browser's own comments, so a bot gains nothing it did not
    // already pass Turnstile for. They stay behind the per-address limiter, which counts them.
    if !own && let Err(e) = gate.verify(&form.token, ip).await {
        return Accept::Refused(e);
    }
    if let Err(e) = gate.record(ip).await {
        return Accept::Refused(e);
    }
    let now = worker::Date::now().as_millis();
    match checked {
        Some(checked) => store_post(store, env, scope, post, checked, &form, now).await,
        None => change_own(store, post, &form, now).await,
    }
}

/// True when `Origin` is exactly this site's origin (scheme, host and port), `Origin: null` with
/// `Sec-Fetch-Site: same-origin`, or, with no `Origin`, `Sec-Fetch-Site: same-origin`. A request with neither is refused.
fn same_origin(req: &Request) -> bool {
    let header = |name: &str| req.headers().get(name).ok().flatten();
    let Ok(url) = req.url() else { return false };
    origin_ok(
        &url.origin().ascii_serialization(),
        header("origin").as_deref(),
        header("sec-fetch-site").as_deref(),
    )
}

/// The pure rule behind [`same_origin`], so scheme and port are tested exactly (the local
/// dev proxy rewrites `Origin`, so the Worker tests cannot send a wrong scheme).
fn origin_ok(site: &str, origin: Option<&str>, fetch_site: Option<&str>) -> bool {
    let same = fetch_site == Some("same-origin");
    match origin {
        // `Origin: null` is what a page sent with `Referrer-Policy: no-referrer` posts; it is
        // trusted only together with `Sec-Fetch-Site: same-origin` (as `js/stats.mjs` does).
        Some(o) => o == site || (same && o == "null"),
        None => same,
    }
}

/// `Some(refusal)` unless the form's key belongs to the browser that wrote the comment.
async fn unowned(store: &D1Store, form: &Form) -> Option<Error> {
    let forbidden = || Error::new(ErrorCode::Forbidden, "not yours");
    let (Some(key), Some(id)) = (&form.key, form.target) else {
        return Some(forbidden());
    };
    let hash = match key_hash(key).await {
        Ok(h) => h,
        Err(e) => return Some(Error::new(ErrorCode::CommentsUnavailable, e.to_string())),
    };
    match comment::is_own(store, &hash, id).await {
        Ok(true) => None,
        Ok(false) => Some(forbidden()),
        Err(e) => Some(Error::new(ErrorCode::CommentsUnavailable, e.to_string())),
    }
}

/// The SHA-256 hex of a cookie key: all that is stored of it.
async fn key_hash(key: &str) -> CoreResult<String> {
    Ok(trust::hex(&WebCrypto::new()?.sha256(key.as_bytes()).await?))
}

async fn store_post(
    store: &D1Store,
    env: &Env,
    scope: &Scope,
    post: plumblog_model::PostId,
    checked: plumblog_store::Checked,
    form: &Form,
    now: u64,
) -> Accept {
    // A browser with no key gets one now; it is set on the answer whatever the outcome.
    let (key, fresh) = if let Some(k) = &form.key {
        (k.clone(), false)
    } else {
        let mut bytes = [0u8; 32];
        let random = WebCrypto::new().and_then(|c| c.random_bytes(&mut bytes));
        if let Err(e) = random {
            console_error!("{} comments: no random bytes: {e}", scope.log_prefix());
            return Accept::Refused(Error::new(ErrorCode::CommentsUnavailable, e.to_string()));
        }
        (trust::key_hex(&bytes), true)
    };
    let hash = match key_hash(&key).await {
        Ok(h) => h,
        Err(e) => {
            return Accept::Refused(Error::new(ErrorCode::CommentsUnavailable, e.to_string()));
        }
    };
    let keyed = |e: Error| {
        if fresh {
            Accept::RefusedKeyed(e, trust::set_cookie(&key))
        } else {
            Accept::Refused(e)
        }
    };
    let report = |m: &str| console_error!("{m}");
    let reply_to = form.target;
    match comment::submit_as(store, scope, post, checked, &hash, reply_to, now, report).await {
        Ok(posted) => {
            use plumblog_store::CommentStatus;
            if posted.status == CommentStatus::Approved {
                let what = crate::plugin_events::Saved::Comment { id: posted.id.0 };
                crate::plugin_events::after(
                    env,
                    scope,
                    what,
                    i64::try_from(now).unwrap_or(0),
                    store.calls(),
                );
            }
            // A blocked browser's comment is stored as spam: no address is kept for it, and the
            // answer stays the plain `pending` so the spammer is not tipped off.
            let kept = !form.subscribe
                || posted.status == CommentStatus::Spam
                || subscribe::after_post(store, env, scope, posted.id, &form.sub_email, now).await;
            let done = match (posted.status == CommentStatus::Approved, kept) {
                (true, true) => Done::Posted,
                (true, false) => Done::PostedNoSub,
                (false, true) => Done::Pending,
                (false, false) => Done::PendingNoSub,
            };
            // The key is set again each time (same value, longer life), with the flag next to it, so a
            // browser that got its key before the flag existed gets the flag now.
            Accept::Stored(done, Some(trust::set_cookie(&key)))
        }
        Err(e) if e.code == ErrorCode::CommentForm => keyed(e),
        Err(e) => {
            console_error!("{} comments: insert failed: {e}", scope.log_prefix());
            keyed(Error::new(ErrorCode::CommentsUnavailable, e.to_string()))
        }
    }
}

/// An edit or delete of the browser's own comment.
async fn change_own(
    store: &D1Store,
    post: plumblog_model::PostId,
    form: &Form,
    now: u64,
) -> Accept {
    let (Some(key), Some(id)) = (&form.key, form.target) else {
        return Accept::Refused(Error::new(ErrorCode::Forbidden, "no key or no comment"));
    };
    let hash = match key_hash(key).await {
        Ok(h) => h,
        Err(e) => {
            return Accept::Refused(Error::new(ErrorCode::CommentsUnavailable, e.to_string()));
        }
    };
    let (done, res) = if form.action == "edit" {
        (
            Done::Edited,
            comment::edit_own(store, &hash, post, id, &form.body, now).await,
        )
    } else {
        (
            Done::Deleted,
            comment::delete_own(store, &hash, post, id, now).await,
        )
    };
    match res {
        Ok(()) => Accept::Stored(done, Some(trust::set_cookie(key))),
        Err(e) => {
            console_error!(
                "comments: own change refused code={} detail={}",
                e.code.as_str(),
                e.detail
            );
            Accept::Refused(e)
        }
    }
}

struct Form {
    name: String,
    body: String,
    token: String,
    remote_ip: Option<String>,
    /// `post` (the default), `edit`, `delete` or `forget`.
    action: String,
    /// The comment an edit or delete is about, or a post answers.
    target: Option<CommentId>,
    /// The browser's key from its cookie, when it has one.
    key: Option<String>,
    /// "Email me about replies" was ticked, and the address it gave (`subscribe::check`).
    subscribe: bool,
    sub_email: String,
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
    let key = header("cookie").and_then(|c| trust::key_from_cookie_header(&c).map(str::to_owned));
    let bytes = req.bytes().await.map_err(|e| bad(&e.to_string()))?;
    if bytes.len() > MAX_FORM_BYTES {
        return Err(bad("body over the cap"));
    }
    let mut form = Form {
        name: String::new(),
        body: String::new(),
        token: String::new(),
        remote_ip,
        action: String::new(),
        target: None,
        key,
        subscribe: false,
        sub_email: String::new(),
    };
    let (mut name, mut body, mut token, mut action, mut target) =
        (false, false, false, false, false);
    let (mut sub, mut sub_email) = (false, false);
    // The first value of each field wins; repeated fields cannot smuggle a second value.
    for (k, v) in worker::url::form_urlencoded::parse(&bytes) {
        match k.as_ref() {
            "name" if !name => (form.name, name) = (v.into_owned(), true),
            "body" if !body => (form.body, body) = (v.into_owned(), true),
            TOKEN_FIELD if !token => (form.token, token) = (v.into_owned(), true),
            "action" if !action => (form.action, action) = (v.into_owned(), true),
            "subscribe" if !sub => (form.subscribe, sub) = (!v.is_empty(), true),
            "sub_email" if !sub_email => (form.sub_email, sub_email) = (v.into_owned(), true),
            // `reply_to` (a post answering) and `id` (an edit or delete) are one number.
            "reply_to" | "id" if !target => {
                form.target = v.parse::<i64>().ok().filter(|n| *n > 0).map(CommentId);
                target = true;
            }
            _ => {}
        }
    }
    Ok(form)
}

/// The JSON answer to a form sent with `Accept: application/json`: the same word or code a
/// redirect would carry in its URL, and the same cookies.
fn answer(
    outcome: std::result::Result<&'static str, ErrorCode>,
    set_cookie: Option<&str>,
) -> Result<Response> {
    let (status, body) = match outcome {
        Ok(word) => (200, serde_json::json!({ "done": word })),
        Err(code) => {
            let status = match code {
                ErrorCode::CommentRateLimited => 429,
                ErrorCode::Forbidden => 403,
                ErrorCode::CommentsUnavailable => 503,
                _ => 400,
            };
            (status, serde_json::json!({ "code": code.as_str() }))
        }
    };
    let mut res = Response::from_json(&body)?.with_status(status);
    let h = res.headers_mut();
    h.set("cache-control", "no-store")?;
    h.set("x-content-type-options", "nosniff")?;
    append_cookies(&mut res, set_cookie)?;
    Ok(res)
}

/// The key cookie as given, and next to it the flag cookie the script reads: set with a key,
/// cleared with the clearing of the key.
fn append_cookies(res: &mut Response, set_cookie: Option<&str>) -> Result<()> {
    let Some(cookie) = set_cookie else {
        return Ok(());
    };
    let h = res.headers_mut();
    h.append("set-cookie", cookie)?;
    let flag = if cookie.contains("Max-Age=0") {
        trust::clear_flag_cookie()
    } else {
        trust::flag_cookie()
    };
    h.append("set-cookie", &flag)
}

/// 303 to the post: `?comment=<word>` ([`Done::word`]), or `?comment=error&code=<code>`. Only fixed strings
/// go into the URL.
fn redirect(
    post_url: &str,
    outcome: std::result::Result<&'static str, ErrorCode>,
    set_cookie: Option<&str>,
) -> Result<Response> {
    let to = match outcome {
        Ok(word) => format!("{post_url}?comment={word}#comments"),
        Err(code) => format!("{post_url}?comment=error&code={}#comments", code.as_str()),
    };
    let Some(cookie) = set_cookie else {
        return Response::redirect_with_status(worker::Url::parse(&to)?, 303);
    };
    // A redirect response has immutable headers in the runtime, so this one is built by hand.
    let mut res = Response::empty()?.with_status(303);
    res.headers_mut()
        .set("location", worker::Url::parse(&to)?.as_str())?;
    append_cookies(&mut res, Some(cookie))?;
    Ok(res)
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
