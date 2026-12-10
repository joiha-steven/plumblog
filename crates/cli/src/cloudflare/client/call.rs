//! A request: its endpoint, path and query values, body and per-call secrets.

use super::super::endpoint::Endpoint;
use super::super::token::ApiToken;
use serde_json::Value;
use std::fmt;
use std::path::PathBuf;

/// Request body.
#[derive(Default)]
pub enum Body {
    #[default]
    None,
    Json(Value),
    /// e.g. multipart for Worker uploads; the caller builds the content type and bytes.
    Raw {
        content_type: String,
        bytes: Vec<u8>,
    },
    /// A file sent as the body without reading it into memory (an R2 object write).
    File {
        content_type: String,
        path: PathBuf,
    },
}

impl fmt::Debug for Body {
    /// Kind and size only: bodies carry secrets (Worker secrets, D1 data).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Json(v) => write!(f, "Json({} bytes)", v.to_string().len()),
            Self::Raw {
                content_type,
                bytes,
            } => write!(f, "Raw({content_type}, {} bytes)", bytes.len()),
            Self::File { content_type, .. } => write!(f, "File({content_type})"),
        }
    }
}

/// One API call: an endpoint from the table plus its path values, query, body and the
/// secrets it carries (hidden from every error).
pub struct Call {
    pub(super) endpoint: Endpoint,
    pub(super) params: Vec<(&'static str, String)>,
    pub(super) query: Vec<(&'static str, String)>,
    pub(super) body: Body,
    pub(super) upload_jwt: Option<ApiToken>,
    pub(super) stats_token: Option<ApiToken>,
    pub(super) secrets: Vec<ApiToken>,
}

impl fmt::Debug for Call {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let query: Vec<&str> = self.query.iter().map(|(k, _)| *k).collect();
        f.debug_struct("Call")
            .field("endpoint", &self.endpoint)
            .field("params", &self.params)
            .field("query_names", &query)
            .field("body", &self.body)
            .field("upload_jwt", &self.upload_jwt)
            .field("stats_token", &self.stats_token)
            .field("secrets", &self.secrets.len())
            .finish()
    }
}

impl Call {
    #[must_use]
    pub fn new(endpoint: Endpoint) -> Self {
        Self {
            endpoint,
            params: Vec::new(),
            query: Vec::new(),
            body: Body::None,
            upload_jwt: None,
            stats_token: None,
            secrets: Vec::new(),
        }
    }

    /// Fills `{name}` in the endpoint path. `{account_id}` comes from the client.
    #[must_use]
    pub fn param(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.params.push((name, value.into()));
        self
    }

    #[must_use]
    pub fn query(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.query.push((name, value.into()));
        self
    }

    #[must_use]
    pub fn json(mut self, body: Value) -> Self {
        self.body = Body::Json(body);
        self
    }

    #[must_use]
    pub fn raw(mut self, content_type: impl Into<String>, bytes: Vec<u8>) -> Self {
        self.body = Body::Raw {
            content_type: content_type.into(),
            bytes,
        };
        self
    }

    /// The body is the file at `path`, streamed with its size as `Content-Length`.
    #[must_use]
    pub fn raw_file(mut self, content_type: impl Into<String>, path: PathBuf) -> Self {
        self.body = Body::File {
            content_type: content_type.into(),
            path,
        };
        self
    }

    /// Required by, and only accepted for, [`Auth::UploadJwt`] endpoints. Hidden in errors.
    #[must_use]
    pub fn upload_jwt(mut self, jwt: ApiToken) -> Self {
        self.upload_jwt = Some(jwt);
        self
    }

    /// Required by, and only accepted for, [`Auth::StatsRead`] endpoints. Hidden in errors.
    #[must_use]
    pub fn stats_token(mut self, token: ApiToken) -> Self {
        self.stats_token = Some(token);
        self
    }

    /// A secret value this call sends (Worker secret, Turnstile secret...): Cloudflare may
    /// echo it in an error, so every error text of this call replaces it with `[hidden]`.
    #[must_use]
    pub fn secret(mut self, value: ApiToken) -> Self {
        self.secrets.push(value);
        self
    }

    #[must_use]
    pub fn endpoint(&self) -> Endpoint {
        self.endpoint
    }
}

impl Call {
    pub(super) fn secret_refs(&self) -> Vec<&ApiToken> {
        self.upload_jwt
            .iter()
            .chain(self.stats_token.iter())
            .chain(self.secrets.iter())
            .collect()
    }
}
