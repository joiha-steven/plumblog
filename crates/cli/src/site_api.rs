//! The site's own API (`/api/v1`), called with an owner API token: `blog theme` and `blog
//! plugin` install packages through it. Every other command talks to Cloudflare directly; this
//! is the one client that talks to the Worker.
//! Error answers (`{"error": "<code>", ...}`) become a [`SiteError`] a caller can act on.

use crate::cloudflare::client::base_override_ok;
use crate::setup::Failure;
use crate::text::{Code, Text};
use plumblog_auth::api_token::ApiTokenSecret;
use plumblog_i18n::key;
use plumblog_model::ErrorCode;
use serde_json::Value;
use std::fmt;
use std::time::Duration;

/// Test-only override of the site's address; accepted only for a loopback `http://` address.
pub const BASE_ENV: &str = "PLUMBLOG_SITE_BASE";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// One call, body included (a package upload); past this the call is reported, never retried
/// (a write could run twice).
pub const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Characters of an unreadable reply kept in an error.
const EXCERPT_CHARS: usize = 120;

/// Why a call to the site did not give the answer asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteError {
    /// 400 `package.invalid`: the site refused a theme; `field` names what, if it said.
    PackageInvalid { field: Option<String> },
    /// 409 `package.incomplete`: files the theme lists are not on the site yet (their SHA-256s).
    PackageIncomplete { missing: Vec<String> },
    /// 409 `package.hosts_added`: the outside hosts and permissions a plugin version adds,
    /// sorted; sent back as `accept_hosts` and `accept_permissions` once the owner says yes.
    HostsAdded {
        hosts: Vec<String>,
        permissions: Vec<String>,
    },
    /// 404 `api.not_found`: the site has no such route. A blog older than this `blog` answers so
    /// for an API it does not have yet; the owner's fix is to deploy, not to retry.
    RouteMissing,
    /// 502 `update.partial`: a plugin Worker deploy stopped after some Cloudflare writes; the
    /// ids of the steps that ran, in order (`d1_created`, `uninstalled:<name>`...).
    Partial { done: Vec<String> },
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
            Self::PackageInvalid { field } => write!(f, "400 package.invalid (field {field:?})"),
            Self::PackageIncomplete { missing } => {
                write!(f, "409 package.incomplete ({} missing)", missing.len())
            }
            Self::HostsAdded { hosts, permissions } => {
                let added = [hosts.as_slice(), permissions].concat();
                write!(f, "409 package.hosts_added ({})", added.join(", "))
            }
            Self::RouteMissing => write!(f, "404 api.not_found"),
            Self::Partial { done } => write!(f, "502 update.partial ({})", done.join(", ")),
            Self::Refused { status, code } => write!(f, "{status} {code}"),
            Self::BadReply { status, excerpt } => {
                write!(f, "{status}: not the API's JSON: {excerpt}")
            }
            Self::Network(e) => write!(f, "no answer: {e}"),
            Self::BaseRefused(b) => write!(f, "site address refused: {b}"),
        }
    }
}

/// The failure a command ends with for a site error it does not handle itself.
pub(crate) fn site_failure(text: &Text, e: &SiteError) -> Failure {
    if matches!(e, SiteError::RouteMissing) {
        return Failure::new(Code::SiteApi, text, key!("cli.error.site_too_old"), &[]);
    }
    Failure::new(
        Code::SiteApi,
        text,
        key!("cli.error.site_api"),
        &[("detail", e.to_string())],
    )
}

/// The strings of list `key` in an error answer; none when absent.
fn strings(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The typed error of an error answer.
#[must_use]
pub fn parse_error(status: u16, body: &str) -> SiteError {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let Some(code) = v.get("error").and_then(Value::as_str) else {
        return SiteError::BadReply {
            status,
            excerpt: body.chars().take(EXCERPT_CHARS).collect(),
        };
    };
    match ErrorCode::parse(code) {
        Some(ErrorCode::PackageInvalid) => SiteError::PackageInvalid {
            field: v.get("field").and_then(Value::as_str).map(str::to_string),
        },
        Some(ErrorCode::PackageIncomplete) => SiteError::PackageIncomplete {
            missing: strings(&v, "missing"),
        },
        Some(ErrorCode::PackageHostsAdded) => SiteError::HostsAdded {
            hosts: strings(&v, "hosts"),
            permissions: strings(&v, "permissions_added"),
        },
        Some(ErrorCode::RouteNotFound) => SiteError::RouteMissing,
        Some(ErrorCode::UpdatePartial) => SiteError::Partial {
            done: strings(&v, "done"),
        },
        _ => SiteError::Refused {
            status,
            code: code.to_string(),
        },
    }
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
    /// Other secrets this caller sends (a Cloudflare token in the body): never in an error.
    hidden: Vec<String>,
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
        Ok(Self {
            agent,
            base,
            token,
            hidden: Vec::new(),
        })
    }

    /// `secret` is replaced in every answer before any of it is parsed, cut or kept.
    #[must_use]
    pub fn hide(mut self, secret: &str) -> Self {
        if !secret.is_empty() {
            self.hidden.push(secret.to_string());
        }
        self
    }

    /// The answer with this client's secrets replaced: the whole text, so an excerpt cut
    /// afterwards can never hold part of one.
    fn scrubbed(&self, text: &str) -> String {
        let bearer = self.token.as_str();
        self.hidden
            .iter()
            .map(String::as_str)
            .chain((!bearer.is_empty()).then_some(bearer))
            .fold(text.to_string(), |t, s| t.replace(s, "[hidden]"))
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

    /// `DELETE <path>`. Never retried by this client.
    ///
    /// # Errors
    /// As [`Self::get`].
    pub fn delete(&self, path: &str) -> Result<Value, SiteError> {
        self.send("DELETE", path, Payload::None)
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

    fn send(&self, method: &str, path: &str, body: Payload) -> Result<Value, SiteError> {
        let url = format!("{}{path}", self.base);
        let auth = format!("Bearer {}", self.token.as_str());
        let sent = if method == "GET" || method == "DELETE" {
            let req = if method == "GET" {
                self.agent.get(&url)
            } else {
                self.agent.delete(&url)
            };
            req.header("Authorization", &auth)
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
        let text = resp
            .into_body()
            .read_to_string()
            .map_err(|e| SiteError::Network(format!("reading the reply: {e}")))?;
        let text = self.scrubbed(&text);
        if !(200..300).contains(&status) {
            return Err(parse_error(status, &text));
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
    fn a_missing_route_is_its_own_error() {
        assert_eq!(
            parse_error(404, r#"{"error":"api.not_found"}"#),
            SiteError::RouteMissing
        );
        // A missing thing on a route that exists stays a plain refusal.
        assert_eq!(
            parse_error(404, r#"{"error":"store.not_found"}"#),
            SiteError::Refused {
                status: 404,
                code: "store.not_found".into()
            }
        );
    }

    #[test]
    fn error_answers_become_typed_errors() {
        // The clean's own codes are gone with its routes: an old answer is just refused.
        assert_eq!(
            parse_error(429, r#"{"error":"media.daily_quota"}"#),
            SiteError::Refused {
                status: 429,
                code: "media.daily_quota".into()
            }
        );
        assert_eq!(
            parse_error(403, r#"{"error":"auth.forbidden"}"#),
            SiteError::Refused {
                status: 403,
                code: "auth.forbidden".into()
            }
        );
        assert_eq!(
            parse_error(
                409,
                r#"{"error":"package.incomplete","missing":["ab","cd"]}"#,
            ),
            SiteError::PackageIncomplete {
                missing: vec!["ab".into(), "cd".into()]
            }
        );
        assert_eq!(
            parse_error(400, r#"{"error":"package.invalid","field":"id"}"#),
            SiteError::PackageInvalid {
                field: Some("id".into())
            }
        );
        assert_eq!(
            parse_error(502, r#"{"error":"update.partial","done":["d1_created"]}"#),
            SiteError::Partial {
                done: vec!["d1_created".into()]
            }
        );
        assert!(matches!(
            parse_error(502, "<html>bad gateway</html>"),
            SiteError::BadReply { status: 502, .. }
        ));
    }
}
