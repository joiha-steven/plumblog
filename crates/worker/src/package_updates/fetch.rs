//! The outgoing GETs of package updates: the daily check's index ([`get_capped`]) and an update
//! install's zip ([`open_capped`], its body handed on unread).
//!
//! GET only, redirects handled here by hand: every address, the first and each `Location`, passes
//! `check_update_url` before it is fetched, at most [`MAX_REDIRECTS`] hops. The request carries
//! nothing of the site: no cookie, `Referer` or `Origin`, and no header but a fixed generic
//! `User-Agent`. The body is capped by `Content-Length` before it is read, and by a running count
//! when the length is missing or false (a zip's reader counts again). The hop itself is behind
//! [`Http`] and [`Open`], so the rules are tested without a network.

use plumblog_model::package::{Reason, check_update_url};
use plumblog_webhook::HTTP_TIMEOUT_MS;
use worker::js_sys;
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::wasm_bindgen_futures::JsFuture;
use worker::web_sys::{
    AbortSignal, Headers, ReadableStream, RequestInit, RequestRedirect, WorkerGlobalScope,
};

/// Redirects followed before the answer is refused.
pub const MAX_REDIRECTS: usize = 3;
/// The only header sent; says nothing of the site.
const USER_AGENT: &str = "plumblog-package-check";

/// The most a zip download may take, headers and body: 25 MiB on a slow host needs more than the
/// index's timeout.
const ZIP_TIMEOUT_MS: u32 = 60_000;

/// Why a fetch ended without a body; a machine code for the log and the cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// An address broke a rule of `check_update_url`.
    Url(Reason),
    /// More than [`MAX_REDIRECTS`] redirects.
    Redirects,
    /// A redirect with no usable `Location`.
    NoLocation,
    /// Not 200..=299 and not a redirect.
    Status(u16),
    /// The body is over the cap.
    TooBig,
    /// A zip answer without a `Content-Length` (it is checked before the body is read).
    NoLength,
    /// No answer within the outgoing timeout.
    Timeout,
    /// The request failed or the body could not be read.
    Network,
    /// The run's subrequests are spent.
    Budget,
}

/// The code of a refused address.
#[must_use]
pub const fn reason_code(r: Reason) -> &'static str {
    match r {
        Reason::Shape => "shape",
        Reason::Number => "number",
        Reason::Identifier => "identifier",
        Reason::Part => "part",
        Reason::Slash => "slash",
        Reason::Bound => "bound",
        Reason::Order => "order",
        Reason::Scheme => "scheme",
        Reason::Host => "host",
        Reason::Port => "port",
        Reason::NotPublic => "not_public",
        Reason::Userinfo => "userinfo",
        Reason::Control => "control",
        Reason::Fragment => "fragment",
        Reason::Length => "length",
    }
}

impl FetchError {
    #[must_use]
    pub fn code(self) -> String {
        match self {
            Self::Url(r) => format!("url_{}", reason_code(r)),
            Self::Redirects => "redirects".to_owned(),
            Self::NoLocation => "no_location".to_owned(),
            Self::Status(s) => format!("status_{s}"),
            Self::TooBig => "too_big".to_owned(),
            Self::NoLength => "no_length".to_owned(),
            Self::Timeout => "timeout".to_owned(),
            Self::Network => "network".to_owned(),
            Self::Budget => "budget".to_owned(),
        }
    }
}

/// What one hop answered.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// A 2xx with its whole body, within the cap.
    Body(Vec<u8>),
    /// A 3xx and its `Location`, if it had a readable one.
    Redirect(Option<String>),
}

/// One GET, redirects not followed: the body of a 2xx up to `cap` bytes, or the redirect.
pub trait Http {
    async fn get(&self, url: &str, cap: usize) -> Result<Answer, FetchError>;
}

/// What one hop of a streamed GET answered.
pub enum Opened<B> {
    /// A 2xx, its body unread, and its `Content-Length` if it sent a readable one.
    Body(B, Option<usize>),
    /// A 3xx and its `Location`, if it had a readable one.
    Redirect(Option<String>),
}

/// One GET, redirects not followed, its body left unread for the caller.
pub trait Open {
    type Body;
    async fn open(&self, url: &str) -> Result<Opened<Self::Body>, FetchError>;
}

/// The subrequests a run may still spend, and what it has spent. The last `reserve` calls are
/// for the write that ends the run, which only [`Budget::spend_reserved`] may take.
#[derive(Debug)]
pub struct Budget {
    left: u32,
    used: u32,
    reserve: u32,
}

impl Budget {
    #[must_use]
    pub const fn new(left: u32, reserve: u32) -> Self {
        Self {
            left,
            used: 0,
            reserve,
        }
    }

    /// Takes one call if one is left beyond the reserve.
    pub fn spend(&mut self) -> bool {
        if self.left <= self.reserve {
            return false;
        }
        self.left -= 1;
        self.used += 1;
        true
    }

    /// Takes one of the reserved calls.
    pub fn spend_reserved(&mut self) -> bool {
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        self.used += 1;
        self.reserve = self.reserve.saturating_sub(1);
        true
    }

    #[must_use]
    pub const fn used(&self) -> u32 {
        self.used
    }
}

/// `location` resolved against the address it came from.
fn resolve(base: &str, location: &str) -> Result<String, FetchError> {
    let base = worker::Url::parse(base).map_err(|_| FetchError::Url(Reason::Shape))?;
    base.join(location)
        .map(|u| u.to_string())
        .map_err(|_| FetchError::Url(Reason::Shape))
}

/// Checks `at` and pays one hop for it: no address is fetched before it passes.
fn hop_allowed(at: &str, budget: &mut Budget) -> Result<(), FetchError> {
    check_update_url(at).map_err(FetchError::Url)?;
    if budget.spend() {
        Ok(())
    } else {
        Err(FetchError::Budget)
    }
}

/// GETs `url` and its redirects (each `Location` checked before it is fetched), each hop paid
/// from `budget`.
///
/// # Errors
/// The first rule the address or an answer breaks.
pub async fn get_capped(
    http: &impl Http,
    url: &str,
    cap: usize,
    budget: &mut Budget,
) -> Result<Vec<u8>, FetchError> {
    let mut at = url.to_owned();
    for hop in 0..=MAX_REDIRECTS {
        hop_allowed(&at, budget)?;
        match http.get(&at, cap).await? {
            Answer::Body(b) => return Ok(b),
            Answer::Redirect(_) if hop == MAX_REDIRECTS => return Err(FetchError::Redirects),
            Answer::Redirect(to) => {
                at = resolve(&at, to.as_deref().ok_or(FetchError::NoLocation)?)?;
            }
        }
    }
    Err(FetchError::Redirects)
}

/// Opens `url` as [`get_capped`] fetches it, the same rules on every hop, and answers the 2xx's
/// body unread with its length: the answer must declare a `Content-Length` of at most `cap`
/// (the reader checks the bytes against it again), so 25 MiB never pass through wasm memory.
///
/// # Errors
/// As [`get_capped`]; [`FetchError::NoLength`] without a `Content-Length`.
pub async fn open_capped<O: Open>(
    http: &O,
    url: &str,
    cap: usize,
    budget: &mut Budget,
) -> Result<(O::Body, usize), FetchError> {
    let mut at = url.to_owned();
    for hop in 0..=MAX_REDIRECTS {
        hop_allowed(&at, budget)?;
        match http.open(&at).await? {
            Opened::Body(_, None) => return Err(FetchError::NoLength),
            Opened::Body(_, Some(n)) if n > cap => return Err(FetchError::TooBig),
            Opened::Body(body, Some(n)) => return Ok((body, n)),
            Opened::Redirect(_) if hop == MAX_REDIRECTS => return Err(FetchError::Redirects),
            Opened::Redirect(to) => {
                at = resolve(&at, to.as_deref().ok_or(FetchError::NoLocation)?)?;
            }
        }
    }
    Err(FetchError::Redirects)
}

/// The Worker's `fetch`. A test build may name another origin ([`TEST_BASE_VAR`]) that every
/// checked address is moved onto, so a local stand-in serves it: the rules above still run on the
/// address as published.
pub struct Wire {
    #[cfg(feature = "contract-tests")]
    base: Option<String>,
}

/// Test builds only: the stand-in's origin (`http://127.0.0.1:<port>`).
#[cfg(feature = "contract-tests")]
const TEST_BASE_VAR: &str = "PLUMBLOG_TEST_PACKAGE_BASE";

impl Wire {
    /// A release build reads no variable, so none can point it elsewhere.
    #[must_use]
    pub fn new(var: impl Fn(&str) -> Option<String>) -> Self {
        #[cfg(feature = "contract-tests")]
        {
            Self {
                base: var(TEST_BASE_VAR),
            }
        }
        #[cfg(not(feature = "contract-tests"))]
        {
            let _ = var;
            Self {}
        }
    }

    #[cfg_attr(
        not(feature = "contract-tests"),
        expect(
            clippy::unused_self,
            reason = "only a test build has a base to move onto"
        )
    )]
    fn target(&self, url: &str) -> String {
        #[cfg(feature = "contract-tests")]
        if let Some(base) = &self.base {
            return rebase(base, url);
        }
        url.to_owned()
    }
}

/// `url` with its origin replaced by `base`.
#[cfg(feature = "contract-tests")]
fn rebase(base: &str, url: &str) -> String {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    let path = rest.find(['/', '?']).map_or("", |i| &rest[i..]);
    format!("{}{path}", base.trim_end_matches('/'))
}

/// What [`Wire::send`] got back: a redirect, or a 2xx and the response.
enum Sent {
    Redirect(Option<String>),
    Ok(worker::Response),
}

impl Wire {
    /// One GET of `url` (moved onto the test base in a test build), redirects not followed,
    /// with nothing of the site on it and `timeout_ms` for the headers and the body read.
    async fn send(&self, url: &str, timeout_ms: u32) -> Result<(Sent, AbortSignal), FetchError> {
        let headers = Headers::new().map_err(|_| FetchError::Network)?;
        headers
            .set("user-agent", USER_AGENT)
            .map_err(|_| FetchError::Network)?;
        // The timer covers the headers and, in the runtime, the body read after them.
        let signal = AbortSignal::timeout_with_u32(timeout_ms);
        let init = RequestInit::new();
        init.set_method("GET");
        init.set_headers(&headers);
        // A 3xx comes back as itself: each hop is checked here before it is followed.
        init.set_redirect(RequestRedirect::Manual);
        init.set_signal(Some(&signal));
        crate::subrequests::count();
        let scope: WorkerGlobalScope = js_sys::global().unchecked_into();
        let sent = JsFuture::from(scope.fetch_with_str_and_init(&self.target(url), &init)).await;
        let raw: worker::web_sys::Response = match sent {
            Ok(r) => r.unchecked_into(),
            Err(_) if signal.aborted() => return Err(FetchError::Timeout),
            Err(e) => {
                // The name only: a message may quote the address.
                let name = js_sys::Reflect::get(&e, &JsValue::from_str("name"))
                    .ok()
                    .and_then(|n| n.as_string());
                worker::console_warn!(
                    "package_updates fetch_failed error_name={}",
                    name.unwrap_or_default()
                );
                return Err(FetchError::Network);
            }
        };
        let status = raw.status();
        let opaque = js_sys::Reflect::get(&raw, &JsValue::from_str("type"))
            .ok()
            .and_then(|t| t.as_string())
            .as_deref()
            == Some("opaqueredirect");
        let resp = worker::Response::from(raw);
        let sent = if opaque || status == 0 {
            Sent::Redirect(None)
        } else if (300..400).contains(&status) {
            Sent::Redirect(resp.headers().get("location").ok().flatten())
        } else if (200..300).contains(&status) {
            Sent::Ok(resp)
        } else {
            return Err(FetchError::Status(status));
        };
        Ok((sent, signal))
    }
}

impl Http for Wire {
    async fn get(&self, url: &str, cap: usize) -> Result<Answer, FetchError> {
        let timeout = u32::try_from(HTTP_TIMEOUT_MS).unwrap_or(u32::MAX);
        match self.send(url, timeout).await? {
            (Sent::Redirect(to), _) => Ok(Answer::Redirect(to)),
            (Sent::Ok(mut resp), signal) => {
                read_capped(&mut resp, cap, &signal).await.map(Answer::Body)
            }
        }
    }
}

impl Open for Wire {
    type Body = ReadableStream;

    async fn open(&self, url: &str) -> Result<Opened<ReadableStream>, FetchError> {
        match self.send(url, ZIP_TIMEOUT_MS).await? {
            (Sent::Redirect(to), _) => Ok(Opened::Redirect(to)),
            (Sent::Ok(resp), _) => {
                let length = declared_length(&resp);
                match resp.body() {
                    worker::ResponseBody::Stream(body) => Ok(Opened::Body(body.clone(), length)),
                    _ => Err(FetchError::Network),
                }
            }
        }
    }
}

/// The answer's `Content-Length`, when it sent a readable one.
fn declared_length(resp: &worker::Response) -> Option<usize> {
    resp.headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<usize>().ok())
}

/// A body read that failed: the timer's abort is a timeout, anything else a network fault.
const fn read_failure(aborted: bool) -> FetchError {
    if aborted {
        FetchError::Timeout
    } else {
        FetchError::Network
    }
}

/// Refused unread when `Content-Length` is over `cap`, and as soon as the bytes read pass it.
async fn read_capped(
    resp: &mut worker::Response,
    cap: usize,
    signal: &AbortSignal,
) -> Result<Vec<u8>, FetchError> {
    use futures_core::Stream;
    if declared_length(resp).is_some_and(|n| n > cap) {
        return Err(FetchError::TooBig);
    }
    let stream = resp.stream().map_err(|_| FetchError::Network)?;
    let mut stream = std::pin::pin!(stream);
    let mut buf = Vec::new();
    while let Some(chunk) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        match chunk {
            Ok(c) => buf.extend_from_slice(&c),
            Err(_) => return Err(read_failure(signal.aborted())),
        }
        if buf.len() > cap {
            return Err(FetchError::TooBig);
        }
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    /// Runs a future whose every await is ready at once (the fakes below).
    fn run<F: Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = Context::from_waker(Waker::noop());
        match f.as_mut().poll(&mut cx) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("a fake awaited something that never finishes"),
        }
    }

    /// Answers each address from a script and records what it was asked.
    struct Script {
        answers: Vec<(&'static str, Result<Answer, FetchError>)>,
        asked: RefCell<Vec<String>>,
    }

    impl Http for Script {
        #[expect(
            clippy::unused_async_trait_impl,
            reason = "a fake that answers at once"
        )]
        async fn get(&self, url: &str, _cap: usize) -> Result<Answer, FetchError> {
            self.asked.borrow_mut().push(url.to_owned());
            match self.answers.iter().find(|(u, _)| *u == url) {
                Some((_, Ok(Answer::Body(b)))) => Ok(Answer::Body(b.clone())),
                Some((_, Ok(Answer::Redirect(l)))) => Ok(Answer::Redirect(l.clone())),
                Some((_, Err(e))) => Err(*e),
                None => panic!("fetched {url}, which the test never allowed"),
            }
        }
    }

    #[expect(clippy::unnecessary_wraps, reason = "the shape of a script entry")]
    fn redirect(to: &str) -> Result<Answer, FetchError> {
        Ok(Answer::Redirect(Some(to.to_owned())))
    }

    fn fetch(
        answers: Vec<(&'static str, Result<Answer, FetchError>)>,
        url: &str,
    ) -> (Result<Vec<u8>, FetchError>, Vec<String>, u32) {
        let http = Script {
            answers,
            asked: RefCell::new(Vec::new()),
        };
        let mut budget = Budget::new(10, 0);
        let got = run(get_capped(&http, url, 100, &mut budget));
        (got, http.asked.into_inner(), budget.used())
    }

    #[test]
    fn a_plain_answer_is_one_call() {
        let (got, asked, used) = fetch(
            vec![("https://a.example/i.json", Ok(Answer::Body(b"{}".to_vec())))],
            "https://a.example/i.json",
        );
        assert_eq!(got, Ok(b"{}".to_vec()));
        assert_eq!(asked, ["https://a.example/i.json"]);
        assert_eq!(used, 1);
    }

    #[test]
    fn redirects_are_followed_and_resolved() {
        let (got, asked, used) = fetch(
            vec![
                ("https://a.example/i.json", redirect("/moved/i.json")),
                (
                    "https://a.example/moved/i.json",
                    redirect("https://b.example/x?y=1"),
                ),
                ("https://b.example/x?y=1", Ok(Answer::Body(b"ok".to_vec()))),
            ],
            "https://a.example/i.json",
        );
        assert_eq!(got, Ok(b"ok".to_vec()));
        assert_eq!(asked.len(), 3);
        assert_eq!(used, 3);
    }

    #[test]
    fn a_third_redirect_is_followed_and_a_fourth_is_not() {
        let hop = |from, to| (from, redirect(to));
        let chain = || {
            vec![
                hop("https://a.example/0", "https://a.example/1"),
                hop("https://a.example/1", "https://a.example/2"),
                hop("https://a.example/2", "https://a.example/3"),
            ]
        };
        let mut three = chain();
        three.push(("https://a.example/3", Ok(Answer::Body(b"x".to_vec()))));
        let (got, asked, used) = fetch(three, "https://a.example/0");
        assert_eq!(got, Ok(b"x".to_vec()));
        assert_eq!((asked.len(), used), (4, 4));
        let mut four = chain();
        four.push(hop("https://a.example/3", "https://a.example/4"));
        let (got, asked, used) = fetch(four, "https://a.example/0");
        assert_eq!(got, Err(FetchError::Redirects));
        assert_eq!(
            (asked.len(), used),
            (4, 4),
            "the original and three redirects"
        );
    }

    #[test]
    fn a_redirect_to_a_refused_host_is_never_fetched() {
        for (to, why) in [
            ("https://127.0.0.1/x", Reason::NotPublic),
            ("https://localhost/x", Reason::NotPublic),
            ("https://169.254.169.254/latest", Reason::NotPublic),
            ("https://10.0.0.5/x", Reason::NotPublic),
            ("https://metadata.google.internal/x", Reason::NotPublic),
            ("https://intranet/x", Reason::NotPublic),
            ("https://[2002:7f00:1::]/", Reason::NotPublic),
            ("https://[fec0::1]/", Reason::NotPublic),
            ("https://[ff02::1]/", Reason::NotPublic),
            ("https://224.0.0.1/", Reason::NotPublic),
            ("https://255.255.255.255/", Reason::NotPublic),
            ("https://198.18.0.1/", Reason::NotPublic),
            ("https://192.0.0.1/", Reason::NotPublic),
            ("https://a.example:8080/", Reason::Port),
            ("http://a.example/x", Reason::Scheme),
            ("//127.0.0.1/x", Reason::NotPublic),
            ("https://u:p@a.example/x", Reason::Userinfo),
            ("https://a.example/x#top", Reason::Fragment),
        ] {
            let (got, asked, used) = fetch(
                vec![("https://a.example/i.json", redirect(to))],
                "https://a.example/i.json",
            );
            assert_eq!(got, Err(FetchError::Url(why)), "{to}");
            assert_eq!(asked, ["https://a.example/i.json"], "{to}");
            assert_eq!(used, 1, "{to}");
        }
    }

    #[test]
    fn the_first_address_is_checked_too() {
        let (got, asked, used) = fetch(vec![], "https://localhost/i.json");
        assert_eq!(got, Err(FetchError::Url(Reason::NotPublic)));
        assert!(asked.is_empty());
        assert_eq!(used, 0);
    }

    #[test]
    fn a_redirect_without_a_location_is_refused() {
        let (got, ..) = fetch(
            vec![("https://a.example/i", Ok(Answer::Redirect(None)))],
            "https://a.example/i",
        );
        assert_eq!(got, Err(FetchError::NoLocation));
    }

    #[test]
    fn errors_pass_through_and_an_empty_budget_stops_the_fetch() {
        let (got, ..) = fetch(
            vec![("https://a.example/i", Err(FetchError::TooBig))],
            "https://a.example/i",
        );
        assert_eq!(got, Err(FetchError::TooBig));
        let http = Script {
            answers: vec![],
            asked: RefCell::new(Vec::new()),
        };
        let mut none = Budget::new(0, 0);
        let got = run(get_capped(&http, "https://a.example/i", 100, &mut none));
        assert_eq!(got, Err(FetchError::Budget));
        assert!(http.asked.borrow().is_empty());
    }

    #[test]
    fn a_body_cut_by_the_timer_is_a_timeout() {
        assert_eq!(read_failure(true), FetchError::Timeout);
        assert_eq!(read_failure(false), FetchError::Network);
    }

    /// Opens each address from a script (a body is its name and length) and records what it was asked.
    struct OpenScript {
        answers: Vec<(&'static str, Opened<&'static str>)>,
        asked: RefCell<Vec<String>>,
    }

    impl Open for OpenScript {
        type Body = &'static str;

        #[expect(
            clippy::unused_async_trait_impl,
            reason = "a fake that answers at once"
        )]
        async fn open(&self, url: &str) -> Result<Opened<&'static str>, FetchError> {
            self.asked.borrow_mut().push(url.to_owned());
            match self.answers.iter().find(|(u, _)| *u == url) {
                Some((_, Opened::Body(b, n))) => Ok(Opened::Body(*b, *n)),
                Some((_, Opened::Redirect(l))) => Ok(Opened::Redirect(l.clone())),
                None => panic!("opened {url}, which the test never allowed"),
            }
        }
    }

    fn to(url: &str) -> Opened<&'static str> {
        Opened::Redirect(Some(url.to_owned()))
    }

    fn open(
        answers: Vec<(&'static str, Opened<&'static str>)>,
        url: &str,
    ) -> (Result<(&'static str, usize), FetchError>, Vec<String>, u32) {
        let http = OpenScript {
            answers,
            asked: RefCell::new(Vec::new()),
        };
        let mut budget = Budget::new(10, 0);
        let got = run(open_capped(&http, url, 100, &mut budget));
        (got, http.asked.into_inner(), budget.used())
    }

    #[test]
    fn open_hands_back_the_body_unread_with_its_length() {
        let (got, asked, used) = open(
            vec![("https://a.example/z.zip", Opened::Body("zip", Some(100)))],
            "https://a.example/z.zip",
        );
        assert_eq!(got, Ok(("zip", 100)));
        assert_eq!((asked.len(), used), (1, 1));
    }

    #[test]
    fn open_follows_a_redirect_to_another_public_host() {
        let (got, asked, used) = open(
            vec![
                ("https://a.example/z.zip", to("https://cdn.example/x/z.zip")),
                ("https://cdn.example/x/z.zip", Opened::Body("zip", Some(7))),
            ],
            "https://a.example/z.zip",
        );
        assert_eq!(got, Ok(("zip", 7)));
        assert_eq!(
            asked,
            ["https://a.example/z.zip", "https://cdn.example/x/z.zip"]
        );
        assert_eq!(used, 2);
    }

    #[test]
    fn open_refuses_a_missing_or_too_large_length_before_any_read() {
        let (got, ..) = open(
            vec![("https://a.example/z", Opened::Body("zip", None))],
            "https://a.example/z",
        );
        assert_eq!(got, Err(FetchError::NoLength));
        let (got, ..) = open(
            vec![("https://a.example/z", Opened::Body("zip", Some(101)))],
            "https://a.example/z",
        );
        assert_eq!(got, Err(FetchError::TooBig));
    }

    #[test]
    fn open_never_fetches_a_refused_address() {
        for (dest, why) in [
            ("https://127.0.0.1/z.zip", Reason::NotPublic),
            ("https://169.254.169.254/latest", Reason::NotPublic),
            ("https://intranet/z.zip", Reason::NotPublic),
            ("http://a.example/z.zip", Reason::Scheme),
            ("https://a.example:8443/z.zip", Reason::Port),
        ] {
            let (got, asked, used) = open(
                vec![("https://a.example/z.zip", to(dest))],
                "https://a.example/z.zip",
            );
            assert_eq!(got, Err(FetchError::Url(why)), "{dest}");
            assert_eq!((asked.len(), used), (1, 1), "{dest}");
        }
        let (got, asked, used) = open(vec![], "https://localhost/z.zip");
        assert_eq!(got, Err(FetchError::Url(Reason::NotPublic)));
        assert!(asked.is_empty());
        assert_eq!(used, 0);
    }

    #[test]
    fn open_stops_after_three_redirects_and_on_an_empty_budget() {
        let chain = vec![
            ("https://a.example/0", to("https://a.example/1")),
            ("https://a.example/1", to("https://a.example/2")),
            ("https://a.example/2", to("https://a.example/3")),
            ("https://a.example/3", to("https://a.example/4")),
        ];
        let (got, asked, _) = open(chain, "https://a.example/0");
        assert_eq!(got, Err(FetchError::Redirects));
        assert_eq!(asked.len(), 4);
        let http = OpenScript {
            answers: vec![],
            asked: RefCell::new(Vec::new()),
        };
        let mut none = Budget::new(0, 0);
        let got = run(open_capped(&http, "https://a.example/z", 100, &mut none));
        assert_eq!(got, Err(FetchError::Budget));
        assert!(http.asked.borrow().is_empty());
    }

    #[test]
    fn codes_are_plain_words() {
        assert_eq!(FetchError::Url(Reason::NotPublic).code(), "url_not_public");
        assert_eq!(FetchError::Status(404).code(), "status_404");
        assert_eq!(FetchError::TooBig.code(), "too_big");
    }

    /// A release build reads no variable: no origin can be swapped in.
    #[cfg(not(feature = "contract-tests"))]
    #[test]
    fn release_builds_read_no_variable() {
        let var = |_: &str| -> Option<String> { panic!("a release build read a variable") };
        let _ = Wire::new(var);
    }

    #[cfg(feature = "contract-tests")]
    #[test]
    fn rebase_keeps_the_path_and_query() {
        assert_eq!(
            rebase("http://127.0.0.1:9/", "https://a.example/p/i.json?x=1"),
            "http://127.0.0.1:9/p/i.json?x=1"
        );
        assert_eq!(
            rebase("http://127.0.0.1:9", "https://a.example"),
            "http://127.0.0.1:9"
        );
    }
}
