//! One request on the wire: URL, a single attempt, retries, the envelope.

use super::super::endpoint::{Auth, Method};
use super::{
    ApiError, ApiErrorKind, Attempt, BAD_TOKEN_CODES, Body, Call, Client, CloudflareMessage,
    EXCERPT_CHARS, GET_TRIES, NO_PERMISSION_CODES, ResultInfo, TRANSFER_STALL, backoff,
    percent_encode, retry_after, retry_wait, valid_segment,
};
use serde_json::Value;
use std::fs;
use std::thread::sleep;

impl Client {
    pub(super) fn url(
        &self,
        call: &Call,
        extra_query: &[(&str, String)],
    ) -> Result<String, ApiError> {
        let spec = call.endpoint.spec();
        let usage = |msg: String| ApiError::usage(Some(call.endpoint), msg);
        let mut path = String::new();
        let mut used = 0;
        for seg in spec.path.split('/').skip(1) {
            path.push('/');
            let Some(name) = seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
                path.push_str(seg);
                continue;
            };
            if name == "object_key" {
                // An R2 key keeps its slashes; every segment is encoded, so no value can add
                // a segment of its own, a query or `..`.
                let key = call
                    .params
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| v.as_str())
                    .ok_or_else(|| usage(format!("{} needs {{{name}}}", spec.path)))?;
                if key.is_empty()
                    || key
                        .split('/')
                        .any(|p| p.is_empty() || p == "." || p == "..")
                {
                    return Err(usage(format!(
                        "refusing {{{name}}} = {:?} in {}",
                        self.scrub(key, &call.secret_refs()),
                        spec.path
                    )));
                }
                used += 1;
                let encoded: Vec<String> = key.split('/').map(percent_encode).collect();
                path.push_str(&encoded.join("/"));
                continue;
            }
            let value = if name == "account_id" {
                self.account_id
                    .as_deref()
                    .ok_or_else(|| usage(format!("no account chosen before {}", spec.path)))?
            } else {
                used += 1;
                call.params
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| v.as_str())
                    .ok_or_else(|| usage(format!("{} needs {{{name}}}", spec.path)))?
            };
            if !valid_segment(value) {
                return Err(usage(format!(
                    "refusing {{{name}}} = {:?} in {}: only letters, digits, - and _",
                    self.scrub(value, &call.secret_refs()),
                    spec.path
                )));
            }
            path.push_str(value);
        }
        if used != call.params.len() {
            return Err(usage(format!(
                "{} got path values it does not use",
                spec.path
            )));
        }
        let mut url = format!("{}{path}", self.base);
        let pairs = call
            .query
            .iter()
            .map(|(k, v)| (*k, v.as_str()))
            .chain(extra_query.iter().map(|(k, v)| (*k, v.as_str())));
        for (i, (k, v)) in pairs.enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(&percent_encode(k));
            url.push('=');
            url.push_str(&percent_encode(v));
        }
        Ok(url)
    }

    pub(super) fn attempt(&self, call: &Call, url: &str, bearer: &str) -> Attempt {
        let spec = call.endpoint.spec();
        let auth = format!("Bearer {bearer}");
        let sent = match spec.method {
            Method::Get => self
                .agent
                .get(url)
                .header("Authorization", &auth)
                .header("Accept", "application/json")
                .call(),
            Method::Delete => self
                .agent
                .delete(url)
                .header("Authorization", &auth)
                .header("Accept", "application/json")
                .call(),
            Method::Post | Method::Put | Method::Patch => {
                let req = match spec.method {
                    Method::Post => self.agent.post(url),
                    Method::Patch => self.agent.patch(url),
                    _ => self.agent.put(url),
                }
                .header("Authorization", &auth)
                .header("Accept", "application/json");
                match &call.body {
                    Body::None => req.send_empty(),
                    Body::Json(v) => req
                        .content_type("application/json")
                        .send(v.to_string().as_bytes()),
                    Body::Raw {
                        content_type,
                        bytes,
                    } => req.content_type(content_type.as_str()).send(bytes),
                    Body::File { content_type, path } => match fs::File::open(path) {
                        // The file's size is the Content-Length; no whole-call limit, only a stall.
                        Ok(file) => req
                            .content_type(content_type.as_str())
                            .config()
                            .timeout_global(None)
                            .timeout_per_read(Some(TRANSFER_STALL))
                            .timeout_per_write(Some(TRANSFER_STALL))
                            .build()
                            .send(&file),
                        Err(e) => return Attempt::Failed(format!("reading the file to send: {e}")),
                    },
                }
            }
        };
        match sent {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let after = retry_after(resp.headers());
                match resp.into_body().read_to_string() {
                    Ok(text) => Attempt::Reply(status, text, after),
                    Err(e) => Attempt::Failed(format!("reading the reply: {e}")),
                }
            }
            Err(e) => Attempt::Failed(e.to_string()),
        }
    }

    pub(super) fn malformed(call: &Call, detail: &str) -> ApiError {
        ApiError {
            kind: ApiErrorKind::Malformed,
            endpoint: Some(call.endpoint),
            status: None,
            errors: Vec::new(),
            detail: detail.to_string(),
            tries: 1,
        }
    }

    pub(super) fn send(
        &self,
        call: &Call,
        extra_query: &[(&str, String)],
    ) -> Result<(Value, Option<ResultInfo>), ApiError> {
        let endpoint = call.endpoint;
        let spec = endpoint.spec();
        // Analytics SQL replies are rows, not the envelope: `Client::status_only` sends them.
        let bearer = match (spec.auth, &call.upload_jwt, &call.stats_token) {
            (Auth::ApiToken, None, None) => self.token.expose(),
            (Auth::UploadJwt, Some(jwt), None) => jwt.expose(),
            _ => {
                return Err(ApiError::usage(
                    Some(endpoint),
                    format!("wrong credentials for {}", spec.path),
                ));
            }
        };
        if spec.method == Method::Get && !matches!(call.body, Body::None) {
            return Err(ApiError::usage(
                Some(endpoint),
                format!("GET {} with a body", spec.path),
            ));
        }
        let url = self.url(call, extra_query)?;
        let max = if spec.method == Method::Get {
            GET_TRIES
        } else {
            1
        };
        let mut tries = 0;
        loop {
            tries += 1;
            let outcome = self.attempt(call, &url, bearer);
            let wait = match &outcome {
                Attempt::Reply(status, _, after) => {
                    retry_wait(*status, *after, backoff(self.retry_delay, tries))
                }
                Attempt::Failed(_) => Some(backoff(self.retry_delay, tries)),
            };
            if tries < max
                && let Some(wait) = wait
            {
                sleep(wait);
                continue;
            }
            return match outcome {
                Attempt::Reply(status, text, _) => self.envelope(call, status, &text, tries),
                Attempt::Failed(detail) => Err(ApiError {
                    kind: ApiErrorKind::Network,
                    endpoint: Some(endpoint),
                    status: None,
                    errors: Vec::new(),
                    detail: self.scrub(&detail, &call.secret_refs()),
                    tries,
                }),
            };
        }
    }

    pub(super) fn envelope(
        &self,
        call: &Call,
        status: u16,
        text: &str,
        tries: u32,
    ) -> Result<(Value, Option<ResultInfo>), ApiError> {
        let endpoint = call.endpoint;
        let secrets = call.secret_refs();
        let parsed: Option<Value> = serde_json::from_str(text).ok();
        let success = parsed
            .as_ref()
            .and_then(|v| v.get("success"))
            .and_then(Value::as_bool);
        let errors: Vec<CloudflareMessage> = parsed
            .as_ref()
            .and_then(|v| v.get("errors"))
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|e| CloudflareMessage {
                        code: e.get("code").and_then(Value::as_i64).unwrap_or(0),
                        message: self.scrub(
                            e.get("message").and_then(Value::as_str).unwrap_or(""),
                            &secrets,
                        ),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ok = (200..300).contains(&status);
        if ok && success == Some(true) {
            let mut parsed = parsed.unwrap_or_default();
            let info = parsed
                .get_mut("result_info")
                .map(Value::take)
                .and_then(|v| serde_json::from_value(v).ok());
            let result = parsed
                .get_mut("result")
                .map(Value::take)
                .unwrap_or_default();
            return Ok((result, info));
        }
        let has = |codes: &[i64]| errors.iter().any(|e| codes.contains(&e.code));
        let kind = if status == 401 || has(BAD_TOKEN_CODES) {
            ApiErrorKind::InvalidToken
        } else if status == 403 || has(NO_PERMISSION_CODES) {
            ApiErrorKind::MissingPermission(endpoint.spec().permission)
        } else if ok && success.is_none() {
            ApiErrorKind::Malformed
        } else {
            ApiErrorKind::Http
        };
        // Scrub the whole reply first: cutting first could keep the head of a secret that
        // straddles the cut.
        let detail = if parsed.is_some() {
            String::new()
        } else {
            let clean = self.scrub(text, &secrets);
            let excerpt: String = clean.chars().take(EXCERPT_CHARS).collect();
            format!("reply was not JSON: {excerpt:?}")
        };
        Err(ApiError {
            kind,
            endpoint: Some(endpoint),
            status: Some(status),
            errors,
            detail,
            tries,
        })
    }
}
