//! The site's own API (`/api/v1`), called with a short-lived bearer token: today only the
//! `media_clean` token `blog media clean` mints for its run ([`crate::media_clean`]). Every
//! other command talks to Cloudflare directly; this is the one client that talks to the Worker.
//! Error answers (`{"error": "<code>", ...}`) become a [`SiteError`] a caller can act on.

use crate::cloudflare::client::base_override_ok;
use plumblog_auth::api_token::ApiTokenSecret;
use plumblog_model::ErrorCode;
use serde_json::Value;
use std::fmt;
use std::time::Duration;

/// Test-only override of the site's address; accepted only for a loopback `http://` address.
pub const BASE_ENV: &str = "PLUMBLOG_SITE_BASE";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// One call, body included. A commit rewrites every place an item's name is stored, which takes
/// seconds on a big site; past this the call is reported, never retried (a write could run twice).
pub const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Characters of an unreadable reply kept in an error.
const EXCERPT_CHARS: usize = 120;

/// Why a call to the site did not give the answer asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteError {
    /// 429 `media.daily_quota`: today's upload cap is used up (staged copies count against it).
    DailyQuota,
    /// `store.daily_limit`: D1's daily row limit (Free plan) is used up until `resets_at` (ms).
    D1DailyLimit { resets_at: Option<i64> },
    /// 429 `api.daily_write_limit`: the site's own daily write budget is used up.
    DailyWriteLimit,
    /// 429 `api.rate_limited`: too many writes this minute; `Retry-After` seconds if sent.
    RateLimited { retry_after: Option<u64> },
    /// 409 `media.anonymity_off`: cleaning needs anonymity mode on.
    AnonymityOff,
    /// 409 `media.clean_conflict`: another clean committed first, or the item changed.
    CleanConflict { media_id: Option<i64> },
    /// 409 `media.clean_missing`: a file an item uses is missing, so the trash deleted nothing.
    CleanMissing,
    /// 413 `media.clean_too_many`: the commit named more items or files than one call checks.
    CleanTooMany {
        limit_items: Option<i64>,
        items: Option<i64>,
        limit_objects: Option<i64>,
        objects: Option<i64>,
    },
    /// 400 `package.invalid`: the site refused a theme; `field` names what, if it said.
    PackageInvalid { field: Option<String> },
    /// 409 `package.incomplete`: files the theme lists are not on the site yet (their SHA-256s).
    PackageIncomplete { missing: Vec<String> },
    /// Any other error answer: its status and stable code (`auth.forbidden`, `input.invalid`...).
    Refused { status: u16, code: String },
    /// An answer that is not the API's JSON (a proxy page, a cut body): status and an excerpt.
    BadReply { status: u16, excerpt: String },
    /// No answer at all: connection, TLS or timeout. Never holds the token.
    Network(String),
    /// The site address is not `https://`, or an override is not loopback.
    BaseRefused(String),
}

impl fmt::Display for SiteError {
    /// For logs and failure details: codes and numbers only, never a token.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DailyQuota => f.write_str("429 media.daily_quota"),
            Self::D1DailyLimit { resets_at } => {
                write!(f, "store.daily_limit (resets_at {resets_at:?})")
            }
            Self::DailyWriteLimit => f.write_str("429 api.daily_write_limit"),
            Self::RateLimited { retry_after } => {
                write!(f, "429 api.rate_limited (retry after {retry_after:?} s)")
            }
            Self::AnonymityOff => f.write_str("409 media.anonymity_off"),
            Self::CleanConflict { media_id } => {
                write!(f, "409 media.clean_conflict (media {media_id:?})")
            }
            Self::CleanMissing => f.write_str("409 media.clean_missing"),
            Self::CleanTooMany { items, objects, .. } => write!(
                f,
                "413 media.clean_too_many (items {items:?}, files {objects:?})"
            ),
            Self::PackageInvalid { field } => write!(f, "400 package.invalid (field {field:?})"),
            Self::PackageIncomplete { missing } => {
                write!(f, "409 package.incomplete ({} missing)", missing.len())
            }
            Self::Refused { status, code } => write!(f, "{status} {code}"),
            Self::BadReply { status, excerpt } => {
                write!(f, "{status}: not the API's JSON: {excerpt}")
            }
            Self::Network(e) => write!(f, "no answer: {e}"),
            Self::BaseRefused(b) => write!(f, "site address refused: {b}"),
        }
    }
}

fn number(v: &Value, name: &str) -> Option<i64> {
    v.get(name).and_then(Value::as_i64)
}

/// The typed error of an error answer. `retry_after` is the `Retry-After` header, if any.
#[must_use]
pub fn parse_error(status: u16, body: &str, retry_after: Option<&str>) -> SiteError {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let Some(code) = v.get("error").and_then(Value::as_str) else {
        return SiteError::BadReply {
            status,
            excerpt: body.chars().take(EXCERPT_CHARS).collect(),
        };
    };
    match ErrorCode::parse(code) {
        Some(ErrorCode::UploadQuota) => SiteError::DailyQuota,
        Some(ErrorCode::DailyLimit) => SiteError::D1DailyLimit {
            resets_at: number(&v, "resets_at"),
        },
        Some(ErrorCode::DailyWriteLimit) => SiteError::DailyWriteLimit,
        Some(ErrorCode::RateLimited) => SiteError::RateLimited {
            retry_after: retry_after.and_then(|s| s.trim().parse().ok()),
        },
        Some(ErrorCode::MediaAnonymityOff) => SiteError::AnonymityOff,
        Some(ErrorCode::MediaCleanConflict) => SiteError::CleanConflict {
            media_id: number(&v, "media_id"),
        },
        Some(ErrorCode::MediaCleanMissing) => SiteError::CleanMissing,
        Some(ErrorCode::MediaCleanTooMany) => SiteError::CleanTooMany {
            limit_items: number(&v, "limit_items"),
            items: number(&v, "items"),
            limit_objects: number(&v, "limit_objects"),
            objects: number(&v, "objects"),
        },
        Some(ErrorCode::PackageInvalid) => SiteError::PackageInvalid {
            field: v.get("field").and_then(Value::as_str).map(str::to_string),
        },
        Some(ErrorCode::PackageIncomplete) => SiteError::PackageIncomplete {
            missing: v
                .get("missing")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        },
        _ => SiteError::Refused {
            status,
            code: code.to_string(),
        },
    }
}

/// `GET /api/v1/media/clean/status` (shape `media_clean_status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanStatus {
    pub left: i64,
    pub objects_left: i64,
    /// D1 rows one commit reads; only counted when asked (`cost`), else `None`.
    pub rows_per_batch: Option<i64>,
    pub trash_queued: i64,
    /// Files and videos the clean leaves alone (they carry metadata it cannot remove).
    pub files_kept: i64,
}

/// What a call sends.
#[derive(Clone, Copy)]
enum Payload<'a> {
    None,
    Json(&'a Value),
    /// Bytes as they are, with their content type.
    Raw(&'a [u8], &'static str),
}

/// The HTTP agent and base address for the site at `origin`; `base_override` (tests,
/// [`BASE_ENV`]) replaces the address only when it is a loopback `http://` one. Shared by
/// [`SiteApi`] and `blog setup owner`, which calls the site before any token exists.
pub(crate) fn connect(
    origin: &str,
    base_override: Option<&str>,
    timeout: Duration,
) -> Result<(ureq::Agent, String), SiteError> {
    let local = match base_override {
        Some(b) if base_override_ok(b) => true,
        Some(b) => {
            return Err(SiteError::BaseRefused(
                b.chars().take(EXCERPT_CHARS).collect(),
            ));
        }
        None if origin.starts_with("https://") => false,
        None => {
            return Err(SiteError::BaseRefused(
                origin.chars().take(EXCERPT_CHARS).collect(),
            ));
        }
    };
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        // A redirect could carry the Authorization header or the body somewhere else.
        .max_redirects(0)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(timeout))
        .user_agent(concat!("plumblog-cli/", env!("CARGO_PKG_VERSION")))
        .https_only(!local);
    if local {
        // A proxy from the environment must not see test traffic or reroute it.
        config = config.proxy(None);
    }
    let base = base_override.unwrap_or(origin).trim_end_matches('/');
    Ok((config.build().into(), base.to_string()))
}

/// The site's API with one bearer token, held in memory only.
pub struct SiteApi {
    agent: ureq::Agent,
    base: String,
    token: ApiTokenSecret,
}

impl fmt::Debug for SiteApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SiteApi")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl SiteApi {
    /// `origin` is the site's `https://` address from the state file; `base_override` (tests,
    /// [`BASE_ENV`]) replaces it only when it is a loopback `http://` address.
    ///
    /// # Errors
    /// [`SiteError::BaseRefused`] for any other address.
    pub fn new(
        origin: &str,
        base_override: Option<&str>,
        token: ApiTokenSecret,
        timeout: Duration,
    ) -> Result<Self, SiteError> {
        let (agent, base) = connect(origin, base_override, timeout)?;
        Ok(Self { agent, base, token })
    }

    /// `GET <path>` (`path` starts with `/api/v1/`), the JSON answer of a 2xx.
    ///
    /// # Errors
    /// [`SiteError`] for an error answer, an unreadable one, or none.
    pub fn get(&self, path: &str) -> Result<Value, SiteError> {
        self.send("GET", path, Payload::None)
    }

    /// `POST <path>` with a JSON body (`None`: no body).
    ///
    /// # Errors
    /// As [`Self::get`]. Never retried: a write could land twice.
    pub fn post(&self, path: &str, body: Option<&Value>) -> Result<Value, SiteError> {
        self.send("POST", path, body.map_or(Payload::None, Payload::Json))
    }

    /// `PUT <path>` with a JSON body (`None`: no body). Never retried by this client.
    ///
    /// # Errors
    /// As [`Self::get`].
    pub fn put(&self, path: &str, body: Option<&Value>) -> Result<Value, SiteError> {
        self.send("PUT", path, body.map_or(Payload::None, Payload::Json))
    }

    /// `PUT <path>` with raw bytes as they are (a package file).
    ///
    /// # Errors
    /// As [`Self::get`].
    pub fn put_raw(&self, path: &str, bytes: &[u8]) -> Result<Value, SiteError> {
        self.send("PUT", path, Payload::Raw(bytes, "application/octet-stream"))
    }

    /// `POST <path>` with a zip's bytes as they are (a package).
    ///
    /// # Errors
    /// As [`Self::get`].
    pub fn post_zip(&self, path: &str, bytes: &[u8]) -> Result<Value, SiteError> {
        self.send("POST", path, Payload::Raw(bytes, "application/zip"))
    }

    /// `POST <path>` with raw JSON bytes as they are (a theme document).
    ///
    /// # Errors
    /// As [`Self::get`].
    pub fn post_raw_json(&self, path: &str, bytes: &[u8]) -> Result<Value, SiteError> {
        self.send("POST", path, Payload::Raw(bytes, "application/json"))
    }

    /// What is left to clean; `cost` also gives `rows_per_batch`, the D1 rows one commit reads
    /// (the call itself reads the content tables once: ask once per run).
    ///
    /// # Errors
    /// As [`Self::get`]; [`SiteError::BadReply`] when the answer lacks a count (or, with
    /// `cost`, `rows_per_batch`).
    pub fn clean_status(&self, cost: bool) -> Result<CleanStatus, SiteError> {
        let path = if cost {
            "/api/v1/media/clean/status?cost=true"
        } else {
            "/api/v1/media/clean/status"
        };
        let v = self.get(path)?;
        let n = |name| {
            number(&v, name).ok_or_else(|| SiteError::BadReply {
                status: 200,
                excerpt: format!("no integer {name:?}"),
            })
        };
        Ok(CleanStatus {
            left: n("left")?,
            objects_left: n("objects_left")?,
            rows_per_batch: if cost {
                Some(n("rows_per_batch")?)
            } else {
                number(&v, "rows_per_batch")
            },
            trash_queued: n("trash_queued")?,
            files_kept: n("files_kept")?,
        })
    }

    fn send(&self, method: &str, path: &str, body: Payload) -> Result<Value, SiteError> {
        let url = format!("{}{path}", self.base);
        let auth = format!("Bearer {}", self.token.as_str());
        let sent = if method == "GET" {
            self.agent
                .get(&url)
                .header("Authorization", &auth)
                .header("Accept", "application/json")
                .call()
        } else {
            let req = if method == "PUT" {
                self.agent.put(&url)
            } else {
                self.agent.post(&url)
            }
            .header("Authorization", &auth)
            .header("Accept", "application/json");
            match body {
                Payload::Json(v) => req
                    .content_type("application/json")
                    .send(v.to_string().as_bytes()),
                Payload::Raw(b, kind) => req.content_type(kind).send(b),
                Payload::None => req.send_empty(),
            }
        };
        // ureq's errors name the URL and the cause, never a request header.
        let resp = sent.map_err(|e| SiteError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = resp
            .into_body()
            .read_to_string()
            .map_err(|e| SiteError::Network(format!("reading the reply: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(parse_error(status, &text, retry_after.as_deref()));
        }
        if text.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|_| SiteError::BadReply {
            status,
            excerpt: text.chars().take(EXCERPT_CHARS).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{SiteError, parse_error};

    #[test]
    fn error_answers_become_typed_errors() {
        assert_eq!(
            parse_error(429, r#"{"error":"media.daily_quota"}"#, None),
            SiteError::DailyQuota
        );
        assert_eq!(
            parse_error(503, r#"{"error":"store.daily_limit","resets_at":5}"#, None),
            SiteError::D1DailyLimit { resets_at: Some(5) }
        );
        assert_eq!(
            parse_error(429, r#"{"error":"api.rate_limited"}"#, Some(" 30")),
            SiteError::RateLimited {
                retry_after: Some(30)
            }
        );
        assert_eq!(
            parse_error(
                409,
                r#"{"error":"media.clean_conflict","media_id":7}"#,
                None
            ),
            SiteError::CleanConflict { media_id: Some(7) }
        );
        assert_eq!(
            parse_error(409, r#"{"error":"media.clean_missing"}"#, None),
            SiteError::CleanMissing
        );
        assert_eq!(
            parse_error(
                413,
                r#"{"error":"media.clean_too_many","limit_items":6,"items":7,"limit_objects":18,"objects":9}"#,
                None
            ),
            SiteError::CleanTooMany {
                limit_items: Some(6),
                items: Some(7),
                limit_objects: Some(18),
                objects: Some(9)
            }
        );
        assert_eq!(
            parse_error(403, r#"{"error":"auth.forbidden"}"#, None),
            SiteError::Refused {
                status: 403,
                code: "auth.forbidden".into()
            }
        );
        assert_eq!(
            parse_error(
                409,
                r#"{"error":"package.incomplete","missing":["ab","cd"]}"#,
                None
            ),
            SiteError::PackageIncomplete {
                missing: vec!["ab".into(), "cd".into()]
            }
        );
        assert_eq!(
            parse_error(400, r#"{"error":"package.invalid","field":"id"}"#, None),
            SiteError::PackageInvalid {
                field: Some("id".into())
            }
        );
        assert!(matches!(
            parse_error(502, "<html>bad gateway</html>", None),
            SiteError::BadReply { status: 502, .. }
        ));
    }
}
