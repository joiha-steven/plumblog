//! Reads a plugin's API call into an [`ApiRequest`], with the answers of
//! [`ApiRequest::parse`]. Written by hand because the derive of an internally tagged enum
//! (`#[serde(tag = "op")]`) buffers the call and decodes every variant again from the buffer:
//! about 20 KB of the Worker's wasm for six small shapes. `request_tests` holds the two to the
//! same answers.

use plumblog_model::plugin_server::{ApiErrorCode, ApiRequest, KNOWN_OPS, LogLevel, ResultKey};
use serde_json::{Map, Value};

type Field<T> = Result<T, ApiErrorCode>;
const BAD: ApiErrorCode = ApiErrorCode::BadRequest;

/// One call: a missing or unknown `op` is `Unsupported`, a known one with missing or wrong
/// fields `BadRequest`; unknown fields are ignored.
pub fn parse(value: Value) -> Field<ApiRequest> {
    let op = value.get("op").and_then(Value::as_str).unwrap_or_default();
    let Some(&op) = KNOWN_OPS.iter().find(|k| **k == op) else {
        return Err(ApiErrorCode::Unsupported);
    };
    let Value::Object(mut m) = value else {
        return Err(BAD);
    };
    Ok(match op {
        "posts.list" => ApiRequest::PostsList {
            cursor: opt_string(&m, "cursor")?,
            limit: opt_u32(&m, "limit")?,
            updated_since: opt(&m, "updated_since", Value::as_i64)?,
        },
        "posts.get" => ApiRequest::PostsGet {
            id: need(&m, "id", Value::as_i64)?,
        },
        "comments.list" => ApiRequest::CommentsList {
            post_id: need(&m, "post_id", Value::as_i64)?,
            cursor: opt_string(&m, "cursor")?,
            limit: opt_u32(&m, "limit")?,
        },
        "results.put" => ApiRequest::ResultsPut {
            key: key(&m)?,
            value: m.remove("value").ok_or(BAD)?,
        },
        "results.delete" => ApiRequest::ResultsDelete { key: key(&m)? },
        _ => ApiRequest::Log {
            level: match need(&m, "level", Value::as_str)? {
                "info" => LogLevel::Info,
                "warn" => LogLevel::Warn,
                "error" => LogLevel::Error,
                _ => return Err(BAD),
            },
            code: need(&m, "code", Value::as_str)?.to_owned(),
            detail: opt_string(&m, "detail")?,
        },
    })
}

/// A field that may be absent or `null`, else must read as `get` reads it.
fn opt<'a, T>(
    m: &'a Map<String, Value>,
    name: &str,
    get: fn(&'a Value) -> Option<T>,
) -> Field<Option<T>> {
    match m.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => get(v).map(Some).ok_or(BAD),
    }
}

fn need<'a, T>(m: &'a Map<String, Value>, name: &str, get: fn(&'a Value) -> Option<T>) -> Field<T> {
    m.get(name).and_then(get).ok_or(BAD)
}

fn opt_string(m: &Map<String, Value>, name: &str) -> Field<Option<String>> {
    Ok(opt(m, name, Value::as_str)?.map(str::to_owned))
}

fn opt_u32(m: &Map<String, Value>, name: &str) -> Field<Option<u32>> {
    opt(m, name, Value::as_u64)?
        .map(|n| u32::try_from(n).map_err(|_| BAD))
        .transpose()
}

fn key(m: &Map<String, Value>) -> Field<ResultKey> {
    ResultKey::try_from(need(m, "key", Value::as_str)?.to_owned()).map_err(|_| BAD)
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
