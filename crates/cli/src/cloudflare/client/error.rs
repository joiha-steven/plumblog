//! What the API answers and how a failure is classified, worded and scrubbed.

use super::super::endpoint::{Endpoint, Method, Permission, TOKENS_PAGE};
use super::BASE_ENV;
use crate::text::{Code, Text};
use plumblog_i18n::key;
use serde::Deserialize;
use std::fmt;

/// One `{code, message}` from the Cloudflare envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudflareMessage {
    pub code: i64,
    pub message: String,
}

/// The envelope's `result_info`: page numbers, or a cursor (R2), depending on the endpoint.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct ResultInfo {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    pub count: Option<u32>,
    pub total_count: Option<u32>,
    pub total_pages: Option<u32>,
    pub cursor: Option<String>,
    /// R2's object list: whether another page follows (the cursor alone does not say).
    pub is_truncated: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiErrorKind {
    /// 401 or a bad-token code: the token is wrong, deleted or rolled.
    InvalidToken,
    /// 403 or a permission code; carries the table's permission for the endpoint.
    MissingPermission(Option<Permission>),
    /// Any other error status or `success: false`.
    Http,
    /// No reply: DNS, connect, TLS, timeout, dropped connection.
    Network,
    /// A reply that is not the Cloudflare envelope.
    Malformed,
    /// `PLUMBLOG_CF_API_BASE` is not a loopback test server.
    BaseRefused,
    /// Refused before sending: a bug in the caller (bad path value, missing account).
    Usage,
}

/// A failed call. Every text in it is scrubbed of the token and the call's secrets.
#[derive(Clone, Debug)]
pub struct ApiError {
    pub kind: ApiErrorKind,
    pub endpoint: Option<Endpoint>,
    pub status: Option<u16>,
    pub errors: Vec<CloudflareMessage>,
    /// Transport error, reply excerpt, refused value or internal diagnostic. Not translated.
    pub detail: String,
    pub tries: u32,
}

impl ApiError {
    pub(in super::super) fn usage(endpoint: Option<Endpoint>, detail: impl Into<String>) -> Self {
        Self {
            kind: ApiErrorKind::Usage,
            endpoint,
            status: None,
            errors: Vec::new(),
            detail: detail.into(),
            tries: 0,
        }
    }

    /// True if any Cloudflare error code in the reply equals `code`.
    #[must_use]
    pub fn has_code(&self, code: i64) -> bool {
        self.errors.iter().any(|e| e.code == code)
    }

    fn is_write(&self) -> bool {
        self.endpoint
            .is_some_and(|e| e.spec().method != Method::Get)
    }

    #[must_use]
    pub fn code(&self) -> Code {
        match self.kind {
            ApiErrorKind::InvalidToken => Code::TokenInvalid,
            ApiErrorKind::MissingPermission(Some(_)) => Code::PermissionMissing,
            ApiErrorKind::MissingPermission(None) => Code::AccessDenied,
            ApiErrorKind::Http => Code::HttpFailed,
            ApiErrorKind::Network if self.is_write() => Code::NetworkWriteUncertain,
            ApiErrorKind::Network => Code::Network,
            ApiErrorKind::Malformed => Code::ReplyMalformed,
            ApiErrorKind::BaseRefused => Code::BaseRefused,
            ApiErrorKind::Usage => Code::Internal,
        }
    }

    /// `HTTP 403; [10000] Authentication error`: Cloudflare's own words, not translated.
    fn reply(&self) -> String {
        let mut parts = Vec::new();
        if let Some(s) = self.status {
            parts.push(format!("HTTP {s}"));
        }
        for e in &self.errors {
            parts.push(format!("[{}] {}", e.code, e.message));
        }
        if self.errors.is_empty() && !self.detail.is_empty() {
            parts.push(self.detail.clone());
        }
        parts.join("; ")
    }

    /// `GET /accounts/{account_id}/d1/database`.
    fn call_name(&self) -> String {
        self.endpoint
            .map(|e| format!("{} {}", e.spec().method.as_str(), e.spec().path))
            .unwrap_or_default()
    }

    /// The message for the owner, in `text`'s language.
    #[must_use]
    pub fn message(&self, text: &Text) -> String {
        let what = self
            .endpoint
            .map(|e| text.t(e.spec().summary, &[]))
            .unwrap_or_default();
        let args = [
            ("what", what),
            ("call", self.call_name()),
            ("reply", self.reply()),
            ("detail", self.detail.clone()),
            ("page", TOKENS_PAGE.to_string()),
            ("var", BASE_ENV.to_string()),
            ("value", self.detail.clone()),
            (
                "tries",
                text.t(
                    key!("cli.error.tries"),
                    &[("count", self.tries.to_string())],
                ),
            ),
            (
                "permission",
                match self.kind {
                    ApiErrorKind::MissingPermission(Some(p)) => p.label(),
                    _ => String::new(),
                },
            ),
            ("token_var", super::super::token::TOKEN_VAR.to_string()),
        ];
        let key = match self.code() {
            Code::TokenInvalid => key!("cli.error.token_invalid"),
            Code::PermissionMissing => key!("cli.error.permission_missing"),
            Code::AccessDenied => key!("cli.error.access_denied"),
            Code::Network => key!("cli.error.network"),
            Code::NetworkWriteUncertain => key!("cli.error.network_write_uncertain"),
            Code::ReplyMalformed => key!("cli.error.reply_malformed"),
            Code::BaseRefused => key!("cli.error.base_refused"),
            Code::Internal => key!("cli.error.internal"),
            _ => key!("cli.error.http_failed"),
        };
        text.t(key, &args)
    }
}

/// Language-free, for logs and `--json`: the code, the call and Cloudflare's reply.
impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} {}",
            self.code().as_str(),
            self.call_name(),
            self.reply()
        )?;
        if !self.errors.is_empty() && !self.detail.is_empty() {
            write!(f, " {}", self.detail)?;
        }
        Ok(())
    }
}

impl std::error::Error for ApiError {}

/// A failed object read: the API said no, or the local sink (a file) could not take the bytes.
#[derive(Debug)]
pub enum ObjectError {
    Api(ApiError),
    /// Opening or writing the destination failed; not retried, and not the API's fault.
    Sink(std::io::Error),
}

impl ObjectError {
    /// As an [`ApiError`], for a caller whose sink cannot fail.
    #[must_use]
    pub fn api(self) -> ApiError {
        match self {
            Self::Api(e) => e,
            Self::Sink(e) => ApiError::usage(None, format!("writing an object: {e}")),
        }
    }
}

impl From<ApiError> for ObjectError {
    fn from(e: ApiError) -> Self {
        Self::Api(e)
    }
}
