//! The Analytics Engine SQL API client: `POST /accounts/<id>/analytics_engine/sql` with the raw
//! SQL as the body and the read token as a bearer. The token is never logged.

use serde_json::{Map, Value};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::wasm_bindgen_futures::JsFuture;
use worker::web_sys::{AbortSignal, Headers, RequestInit, Response, WorkerGlobalScope};
use worker::{Env, js_sys};

use super::sql::Dataset;

/// The Worker binding with the site marker the dataset is named after (`blog deploy` sets
/// it: crates/cli `setup::MARKER_BINDING`).
const MARKER_VAR: &str = "PLUMBLOG_SITE_ID";
/// A query that has not answered by then is a failure; the next run retries.
const TIMEOUT_MS: u32 = 15_000;
/// How much of a failed answer's body the log keeps.
const BODY_LOGGED: usize = 200;

/// Why a query gave no rows.
#[derive(Debug, PartialEq, Eq)]
pub enum AeError {
    /// 401 or 403: the token is wrong or lacks Account Analytics Read (`stats.token_rejected`).
    TokenRejected(u16),
    /// Anything else (`stats.sql_failed`): the status (0: no answer) and the start of the body.
    Failed(u16, String),
}

impl AeError {
    /// The log code.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::TokenRejected(_) => "stats.token_rejected",
            Self::Failed(..) => "stats.sql_failed",
        }
    }
}

impl std::fmt::Display for AeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TokenRejected(s) => write!(f, "{} status={s}", self.code()),
            Self::Failed(s, body) => write!(f, "{} status={s} body={body:?}", self.code()),
        }
    }
}

/// One answer row: column name to value.
pub type AeRow = Map<String, Value>;

/// A numeric column: `ClickHouse` sends 64-bit integers as JSON strings, others as numbers.
#[must_use]
pub fn num(row: &AeRow, key: &str) -> Option<f64> {
    match row.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|f| f.is_finite()),
        _ => None,
    }
}

/// A numeric column as a whole count (0 when absent or not a number).
#[must_use]
pub fn count(row: &AeRow, key: &str) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "counts are far below i64::MAX; a NaN or absent value is 0"
    )]
    num(row, key).map_or(0, |f| f.round() as i64)
}

/// A text column ("" when absent).
#[must_use]
pub fn text<'a>(row: &'a AeRow, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The `data` rows of a `FORMAT JSON` answer.
///
/// # Errors
/// The body is not JSON or has no `data` array of objects.
pub fn parse(body: &str) -> Result<Vec<AeRow>, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("not JSON: {e}"))?;
    let data = v
        .get("data")
        .and_then(Value::as_array)
        .ok_or("no data array")?;
    data.iter()
        .map(|r| {
            r.as_object()
                .cloned()
                .ok_or_else(|| "a row is not an object".to_owned())
        })
        .collect()
}

/// What a site needs to read its stats; [`Client::from_env`] says which part is missing.
pub struct Client {
    url: String,
    token: String,
    pub dataset: Dataset,
}

impl Client {
    /// The client, or the name of the first secret or binding missing or malformed.
    ///
    /// # Errors
    /// The missing name (never its value).
    pub fn from_env(env: &Env) -> Result<Self, &'static str> {
        let get = |name: &'static str| -> Result<String, &'static str> {
            env.secret(name)
                .map(|s| s.to_string())
                .ok()
                .filter(|s| !s.trim().is_empty())
                .ok_or(name)
        };
        let account = get(plumblog_model::STATS_ACCOUNT_ID)?;
        let token = get(plumblog_model::STATS_READ_TOKEN)?;
        let dataset = env
            .var(MARKER_VAR)
            .ok()
            .and_then(|m| Dataset::from_marker(&m.to_string()))
            .ok_or(MARKER_VAR)?;
        // The id goes into the URL: hex only, so it can never add a path or a host.
        let account = account.trim();
        if account.len() > 64 || !account.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(plumblog_model::STATS_ACCOUNT_ID);
        }
        Ok(Self {
            url: format!(
                "https://api.cloudflare.com/client/v4/accounts/{account}/analytics_engine/sql"
            ),
            token: token.trim().to_owned(),
            dataset,
        })
    }

    /// Runs one query (1 subrequest).
    ///
    /// # Errors
    /// [`AeError`]: the token refused, or any other failure.
    pub async fn query(&self, sql: &str) -> Result<Vec<AeRow>, AeError> {
        let (status, body) = self.post(sql).await.map_err(|e| AeError::Failed(0, e))?;
        match status {
            200..=299 => parse(&body).map_err(|e| AeError::Failed(status, e)),
            401 | 403 => Err(AeError::TokenRejected(status)),
            _ => {
                let mut cut = BODY_LOGGED.min(body.len());
                while !body.is_char_boundary(cut) {
                    cut -= 1;
                }
                Err(AeError::Failed(status, body[..cut].to_owned()))
            }
        }
    }

    async fn post(&self, sql: &str) -> Result<(u16, String), String> {
        let js = |e: JsValue| format!("{e:?}");
        let h = Headers::new().map_err(js)?;
        h.set("authorization", &format!("Bearer {}", self.token))
            .map_err(js)?;
        h.set("content-type", "text/plain").map_err(js)?;
        let init = RequestInit::new();
        init.set_method("POST");
        init.set_headers(&h);
        init.set_body(&JsValue::from_str(sql));
        let signal = AbortSignal::timeout_with_u32(TIMEOUT_MS);
        init.set_signal(Some(&signal));
        crate::subrequests::count();
        let scope: WorkerGlobalScope = js_sys::global().unchecked_into();
        let res = JsFuture::from(scope.fetch_with_str_and_init(&self.url, &init))
            .await
            .map_err(|e| {
                // The error's name only: a message could quote the request.
                js_sys::Reflect::get(&e, &JsValue::from_str("name"))
                    .ok()
                    .and_then(|n| n.as_string())
                    .unwrap_or_else(|| "fetch failed".into())
            })?;
        let res: Response = res.unchecked_into();
        let status = res.status();
        let body = JsFuture::from(res.text().map_err(js)?)
            .await
            .map_err(|_| "body unreadable".to_owned())?
            .as_string()
            .unwrap_or_default();
        Ok((status, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_come_as_numbers_or_strings() {
        let rows =
            parse(r#"{"meta":[],"data":[{"a":"12","b":3.5,"c":"x","d":null,"e":"1e3"}],"rows":1}"#)
                .expect("parses");
        let r = &rows[0];
        assert_eq!(num(r, "a"), Some(12.0));
        assert_eq!(num(r, "b"), Some(3.5));
        assert_eq!(num(r, "c"), None);
        assert_eq!(num(r, "d"), None);
        assert_eq!(count(r, "e"), 1000);
        assert_eq!(count(r, "missing"), 0);
        assert_eq!(text(r, "c"), "x");
        assert_eq!(text(r, "a"), "12");
    }

    #[test]
    fn malformed_answers_are_errors() {
        assert!(parse("<html>").is_err());
        assert!(parse(r#"{"meta":[]}"#).is_err());
        assert!(parse(r#"{"data":[1]}"#).is_err());
        assert_eq!(parse(r#"{"data":[]}"#), Ok(vec![]));
    }
}
