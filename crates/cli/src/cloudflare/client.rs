//! Blocking client for the Cloudflare REST API.
//!
//! Envelope `{success, errors: [{code, message}], result, result_info}`:
//! <https://developers.cloudflare.com/fundamentals/api/how-to/make-api-calls/>

use super::token::ApiToken;
use std::fmt::{self, Write};
use std::time::Duration;

/// The only host the token is ever sent to, outside tests.
pub const DEFAULT_BASE: &str = "https://api.cloudflare.com/client/v4";
/// Test-only base override; accepted only for a loopback `http://` address.
pub const BASE_ENV: &str = "PLUMBLOG_CF_API_BASE";

/// Tries per GET (writes are tried once: a retried write could run twice).
const GET_TRIES: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_millis(500);
/// The longest `Retry-After` a retry waits for; a server asking for more is reported, not obeyed.
pub(super) const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Whole call, body included; a Worker upload is about 1 MB.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// An object transfer has no whole-call limit (a file can be gigabytes); it fails when no
/// bytes move for this long.
pub(super) const TRANSFER_STALL: Duration = Duration::from_secs(120);
/// Cloudflare error codes that mean the token is wrong (wrangler treats 9106 the same way).
const BAD_TOKEN_CODES: &[i64] = &[1000, 9106];
/// Codes Cloudflare returns when a valid token lacks a permission or account access.
const NO_PERMISSION_CODES: &[i64] = &[9109, 10000, 10405];
/// Characters of a non-JSON reply kept in an error, after scrubbing.
const EXCERPT_CHARS: usize = 200;
/// Stops a paging loop on a server that never says it is done.
const MAX_PAGES: u32 = 1000;

mod call;
mod calls;
mod error;
mod object;
mod transport;

pub use call::{Body, Call};
pub use error::{ApiError, ApiErrorKind, CloudflareMessage, ObjectError, ResultInfo};

/// The Cloudflare API, authenticated with one token.
pub struct Client {
    agent: ureq::Agent,
    base: String,
    token: ApiToken,
    account_id: Option<String>,
    retry_delay: Duration,
    /// Largest object sent in one REST PUT; a bigger one goes up in parts (see [`super::s3`]).
    r2_put_max: u64,
    /// Part size of such an upload.
    r2_part: u64,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("base", &self.base)
            .field("token", &self.token)
            .field("account_id", &self.account_id)
            .finish_non_exhaustive()
    }
}

/// Checks a base URL override. Only loopback over plain HTTP passes, so a stray or hostile
/// env value can never send the token to another host.
pub(crate) fn base_override_ok(base: &str) -> bool {
    let Some(rest) = base
        .strip_prefix("http://127.0.0.1")
        .or_else(|| base.strip_prefix("http://[::1]"))
    else {
        return false;
    };
    // After the host: nothing, `:port`, then nothing or a path. Anything else (`@`, `.`) could
    // turn the loopback text into userinfo or a subdomain of another host.
    let after_port = match rest.strip_prefix(':') {
        Some(p) => {
            let digits = p.bytes().take_while(u8::is_ascii_digit).count();
            if !p[..digits].parse::<u16>().is_ok_and(|n| n > 0) {
                return false;
            }
            &p[digits..]
        }
        None => rest,
    };
    (after_port.is_empty() || after_port.starts_with('/'))
        && after_port
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b))
}

fn scrub_control(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// Path values become URL segments; only id-like text may, so no value can add a segment,
/// a query or `..`.
fn valid_segment(v: &str) -> bool {
    !v.is_empty()
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// What one object-read attempt produced.
enum ObjectAttempt<W> {
    /// Status, error text or etag, `Retry-After`; the body went to the sink on a 200.
    Reply(u16, String, Option<String>, Option<W>, Option<Duration>),
    Failed(String),
    TooBig,
    Sink(std::io::Error),
}

/// Cloudflare's R2 error code for a bucket that does not exist (a 404 that is not a missing object).
const NO_SUCH_BUCKET: i64 = 10006;

/// What one attempt produced, before deciding on a retry.
enum Attempt {
    /// Status, body, `Retry-After`.
    Reply(u16, String, Option<Duration>),
    Failed(String),
}

impl Client {
    /// A client for [`DEFAULT_BASE`], or `base_override` if it is a loopback test server.
    ///
    /// # Errors
    /// `BaseRefused` if `base_override` is not `http://127.0.0.1[:port]` or
    /// `http://[::1][:port]`.
    pub fn new(token: ApiToken, base_override: Option<&str>) -> Result<Self, ApiError> {
        if let Some(b) = base_override
            && !base_override_ok(b)
        {
            let shown = scrub_control(&b.replace(token.expose(), "[hidden]"));
            return Err(ApiError {
                kind: ApiErrorKind::BaseRefused,
                ..ApiError::usage(None, shown)
            });
        }
        let local = base_override.is_some();
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // A redirect could carry the Authorization header somewhere else.
            .max_redirects(0)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(CALL_TIMEOUT))
            .user_agent(concat!("plumblog-cli/", env!("CARGO_PKG_VERSION")))
            .https_only(!local);
        if local {
            // A proxy from the environment must not see test traffic or reroute it.
            config = config.proxy(None);
        }
        Ok(Self {
            agent: config.build().into(),
            base: base_override.map_or_else(
                || DEFAULT_BASE.to_string(),
                |b| b.trim_end_matches('/').to_string(),
            ),
            token,
            account_id: None,
            retry_delay: RETRY_DELAY,
            r2_put_max: super::s3::REST_PUT_MAX,
            r2_part: super::s3::PART_SIZE,
        })
    }

    /// [`Client::new`] with the override read from `PLUMBLOG_CF_API_BASE` (empty = unset).
    ///
    /// # Errors
    /// As [`Client::new`].
    pub fn from_env(token: ApiToken) -> Result<Self, ApiError> {
        let base = std::env::var(BASE_ENV).ok().filter(|v| !v.is_empty());
        Self::new(token, base.as_deref())
    }

    /// The account every `{account_id}` path uses.
    ///
    /// # Errors
    /// `Usage` if `id` is not id-like.
    pub fn set_account(&mut self, id: &str) -> Result<(), ApiError> {
        if !valid_segment(id) {
            return Err(ApiError::usage(
                None,
                format!("not a Cloudflare account id: {:?}", self.scrub(id, &[])),
            ));
        }
        self.account_id = Some(id.to_string());
        Ok(())
    }

    /// True when talking to a loopback test server instead of Cloudflare.
    #[must_use]
    pub fn is_local(&self) -> bool {
        self.base != DEFAULT_BASE
    }

    #[must_use]
    pub fn account_id(&self) -> Option<&str> {
        self.account_id.as_deref()
    }

    /// First wait between GET tries (doubles each time). Tests set zero.
    pub fn set_retry_delay(&mut self, delay: Duration) {
        self.retry_delay = delay;
    }

    /// Where R2 object writes switch from one REST PUT to an upload in parts, and the part
    /// size. Tests set small sizes so a few bytes take the multipart path.
    pub fn set_r2_parts(&mut self, put_max: u64, part: u64) {
        self.r2_put_max = put_max;
        self.r2_part = part.max(1);
    }

    /// `(put_max, part)`, as [`Client::set_r2_parts`] sets them.
    #[must_use]
    pub fn r2_parts(&self) -> (u64, u64) {
        (self.r2_put_max, self.r2_part)
    }

    pub(super) fn agent(&self) -> &ureq::Agent {
        &self.agent
    }

    /// Also read by `deploy::plugins`, which sends it to the blog's own origin only.
    pub(crate) fn token(&self) -> &ApiToken {
        &self.token
    }

    pub(super) fn retry_delay(&self) -> Duration {
        self.retry_delay
    }

    /// R2's S3 API for this account: `https://<account_id>.r2.cloudflarestorage.com`, or under
    /// the loopback test base, so a test never sends anything to Cloudflare.
    pub(super) fn s3_base(&self) -> Result<String, ApiError> {
        let account = self
            .account_id
            .as_deref()
            .ok_or_else(|| ApiError::usage(None, "no account chosen before an S3 call"))?;
        Ok(if self.is_local() {
            format!("{}{}", self.base, super::s3::LOCAL_PREFIX)
        } else {
            format!("https://{account}.r2.cloudflarestorage.com")
        })
    }

    /// Whether `other` is this client's own API token (a token meant to be narrower must
    /// not be the broad one).
    pub(crate) fn is_own_token(&self, other: &ApiToken) -> bool {
        self.token.expose() == other.expose()
    }

    /// Replaces the token and `extra` secrets wherever they might be echoed back.
    pub(crate) fn scrub(&self, text: &str, extra: &[&ApiToken]) -> String {
        let mut s = text.to_string();
        for secret in std::iter::once(&self.token).chain(extra.iter().copied()) {
            let v = secret.expose();
            if !v.is_empty() {
                s = s.replace(v, "[hidden]");
            }
        }
        scrub_control(&s)
    }
}

// What the tests below reach through `use super::*`.
#[cfg(test)]
use {super::endpoint::Endpoint, crate::text::Text};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn base_override_accepts_only_loopback_http() {
        for ok in [
            "http://127.0.0.1:8787",
            "http://127.0.0.1:8787/",
            "http://127.0.0.1:1/client/v4",
            "http://[::1]:9000",
            "http://[::1]",
        ] {
            assert!(base_override_ok(ok), "{ok}");
        }
        for bad in [
            "https://api.cloudflare.com/client/v4",
            "http://127.0.0.1.evil.example:80",
            "http://127.0.0.1:80@evil.example",
            "http://127.0.0.1:0",
            "http://127.0.0.1:99999",
            "http://localhost:8787",
            "http://127.0.0.1:80/x?y=1",
            "http://127.0.0.1:80#frag",
            "ftp://127.0.0.1:21",
            "",
        ] {
            assert!(!base_override_ok(bad), "{bad}");
            let err = Client::new(ApiToken::new("t").unwrap(), Some(bad)).unwrap_err();
            assert_eq!(err.kind, ApiErrorKind::BaseRefused, "{bad}");
            assert!(err.message(&Text::new("en")).contains(BASE_ENV), "{bad}");
        }
    }

    #[test]
    fn path_values_cannot_escape_their_segment() {
        let mut c = Client::new(
            ApiToken::new("tok_abc").unwrap(),
            Some("http://127.0.0.1:9"),
        )
        .unwrap();
        c.set_account("acc1").unwrap();
        let url = c
            .url(
                &Call::new(Endpoint::D1Query).param("database_id", "db-1"),
                &[],
            )
            .unwrap();
        assert_eq!(
            url,
            "http://127.0.0.1:9/accounts/acc1/d1/database/db-1/query"
        );
        for bad in ["..", "a/b", "a?b", "", "a b", "a%2F"] {
            let call = Call::new(Endpoint::D1Query).param("database_id", bad);
            assert_eq!(
                c.url(&call, &[]).unwrap_err().kind,
                ApiErrorKind::Usage,
                "{bad}"
            );
        }
        // Missing, and unused, path values are refused too.
        assert!(c.url(&Call::new(Endpoint::D1Query), &[]).is_err());
        assert!(
            c.url(&Call::new(Endpoint::D1List).param("database_id", "x"), &[])
                .is_err()
        );
        let q = c
            .url(
                &Call::new(Endpoint::ZonesList).query("name", "a b&c=d"),
                &[],
            )
            .unwrap();
        assert!(q.ends_with("/zones?name=a%20b%26c%3Dd"), "{q}");
        assert!(c.set_account("../x").is_err());
        // An account id holding the token is refused without echoing it.
        let err = c.set_account("tok_abc/").unwrap_err();
        assert!(!err.detail.contains("tok_abc"), "{}", err.detail);
    }

    #[test]
    fn an_object_key_keeps_its_slashes_and_nothing_else() {
        let mut c = Client::new(
            ApiToken::new("tok_abc").unwrap(),
            Some("http://127.0.0.1:9"),
        )
        .unwrap();
        c.set_account("acc1").unwrap();
        let url = |key: &str| {
            c.url(
                &Call::new(Endpoint::R2ObjectGet)
                    .param("bucket_name", "site-media")
                    .param("object_key", key),
                &[],
            )
        };
        assert_eq!(
            url("media/Xy_-1/a b?#.png").unwrap(),
            "http://127.0.0.1:9/accounts/acc1/r2/buckets/site-media/objects/media/Xy_-1/a%20b%3F%23.png"
        );
        for bad in ["", "/a", "a//b", "a/../b", "a/./b", ".."] {
            assert_eq!(url(bad).unwrap_err().kind, ApiErrorKind::Usage, "{bad}");
        }
    }

    #[test]
    fn debug_never_shows_bodies_or_secrets() {
        let secret = "s3cr3t-webhook-key-value";
        let call = Call::new(Endpoint::SecretPut)
            .param("script_name", "blog")
            .query("q", secret)
            .json(json!({"name": "WEBHOOK_KEY", "text": secret, "type": "secret_text"}))
            .secret(ApiToken::new(secret).unwrap());
        let shown = format!("{call:?}");
        assert!(!shown.contains(secret), "{shown}");
        assert!(
            shown.contains("SecretPut") && shown.contains("bytes"),
            "{shown}"
        );
        let raw = Call::new(Endpoint::VersionUpload).raw("multipart/form-data", secret.into());
        assert!(!format!("{raw:?}").contains(secret));
    }
}

/// The pause before try `tries + 1`: the base delay doubled per try.
pub(super) fn backoff(base: Duration, tries: u32) -> Duration {
    base * 2u32.pow(tries - 1)
}

/// `Retry-After` in its seconds form; a date or junk is ignored (the backoff applies).
pub(super) fn retry_after(headers: &ureq::http::HeaderMap) -> Option<Duration> {
    let secs = headers
        .get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(Duration::from_secs(secs))
}

/// How long to wait before retrying a reply, or `None` when it is not worth retrying: 5xx
/// and 429 are, but a 429 asking for more than [`MAX_RETRY_AFTER`] is reported instead.
pub(super) fn retry_wait(
    status: u16,
    after: Option<Duration>,
    backoff: Duration,
) -> Option<Duration> {
    if status == 429 {
        return match after {
            Some(a) if a > MAX_RETRY_AFTER => None,
            Some(a) => Some(a.max(backoff)),
            None => Some(backoff),
        };
    }
    (status >= 500).then_some(backoff)
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    const B: Duration = Duration::from_millis(500);

    #[test]
    fn retry_after_sets_the_wait_and_is_capped() {
        let s = Duration::from_secs;
        assert_eq!(retry_wait(429, Some(s(2)), B), Some(s(2)));
        assert_eq!(retry_wait(429, Some(s(0)), B), Some(B));
        assert_eq!(retry_wait(429, None, B), Some(B));
        assert_eq!(retry_wait(429, Some(s(60)), B), Some(s(60)));
        assert_eq!(retry_wait(429, Some(s(61)), B), None);
        assert_eq!(retry_wait(503, Some(s(1000)), B), Some(B));
        assert_eq!(retry_wait(404, None, B), None);
    }
}
