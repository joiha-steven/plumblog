//! R2 object bytes: read into a sink, write, and status-only calls.

use super::super::endpoint::{Auth, Method};
use super::{
    ApiError, ApiErrorKind, Attempt, Body, Call, Client, GET_TRIES, NO_SUCH_BUCKET, ObjectAttempt,
    ObjectError, TRANSFER_STALL, backoff, retry_after, retry_wait,
};
use std::io::{Read, Write as IoWrite};
use std::thread::sleep;

impl Client {
    /// A GET whose reply is the object's own bytes, not an envelope (R2 object read). `None`
    /// for a 404, as wrangler's `getR2Object` treats it, unless Cloudflare says the bucket
    /// is missing. Tried up to 3 times on 5xx or network errors, like any GET. The body is
    /// held in memory: more than `max_bytes` is an error, so a wrong size cannot fill it.
    ///
    /// # Errors
    /// As [`Client::call_page`]; `Usage` for a call that is not a GET; `Malformed` for a
    /// body over `max_bytes`.
    pub fn get_object_into<W: IoWrite>(
        &self,
        call: &Call,
        max_bytes: u64,
        open: &dyn Fn() -> std::io::Result<W>,
    ) -> Result<Option<(W, Option<String>)>, ObjectError> {
        let endpoint = call.endpoint;
        let spec = endpoint.spec();
        if spec.method != Method::Get
            || spec.auth != Auth::ApiToken
            || !matches!(call.body, Body::None)
        {
            return Err(ApiError::usage(
                Some(endpoint),
                format!("{} is not a plain GET", spec.path),
            )
            .into());
        }
        let url = self.url(call, &[])?;
        let mut tries = 0;
        loop {
            tries += 1;
            let outcome = self.attempt_object(&url, max_bytes, open);
            let wait = match &outcome {
                ObjectAttempt::Reply(status, _, _, _, after) => {
                    retry_wait(*status, *after, backoff(self.retry_delay, tries))
                }
                ObjectAttempt::Failed(_) => Some(backoff(self.retry_delay, tries)),
                ObjectAttempt::TooBig | ObjectAttempt::Sink(_) => None,
            };
            if tries < GET_TRIES
                && let Some(wait) = wait
            {
                sleep(wait);
                continue;
            }
            return match outcome {
                ObjectAttempt::Reply(200, _, etag, Some(sink), _) => Ok(Some((sink, etag))),
                ObjectAttempt::Reply(status, text, ..) => {
                    match self.envelope(call, status, &text, tries) {
                        Err(e) if status == 404 && !e.has_code(NO_SUCH_BUCKET) => Ok(None),
                        Err(e) => Err(e.into()),
                        Ok(_) => Err(Self::malformed(
                            call,
                            "an unexpected reply to an object read",
                        )
                        .into()),
                    }
                }
                ObjectAttempt::TooBig => Err(Self::malformed(
                    call,
                    &format!("the object is larger than {max_bytes} bytes"),
                )
                .into()),
                ObjectAttempt::Sink(e) => Err(ObjectError::Sink(e)),
                ObjectAttempt::Failed(detail) => Err(ApiError {
                    kind: ApiErrorKind::Network,
                    endpoint: Some(endpoint),
                    status: None,
                    errors: Vec::new(),
                    detail: self.scrub(&detail, &call.secret_refs()),
                    tries,
                }
                .into()),
            };
        }
    }

    /// A PUT of raw bytes whose reply matters only as a status (R2 object write: wrangler's
    /// `putRemoteObject` reads nothing else). Sent once, like any write.
    ///
    /// # Errors
    /// As [`Client::call_page`]; `Usage` for a call that is not a raw-body PUT.
    pub fn put_object(&self, call: &Call) -> Result<(), ApiError> {
        let endpoint = call.endpoint;
        let spec = endpoint.spec();
        if spec.method != Method::Put
            || spec.auth != Auth::ApiToken
            || !matches!(call.body, Body::Raw { .. } | Body::File { .. })
        {
            return Err(ApiError::usage(
                Some(endpoint),
                format!("{} is not a raw PUT", spec.path),
            ));
        }
        let url = self.url(call, &[])?;
        match self.attempt(call, &url, self.token.expose()) {
            Attempt::Reply(status, ..) if (200..300).contains(&status) => Ok(()),
            // Never a success outside 2xx, so this is always the classified error.
            Attempt::Reply(status, text, _) => self.envelope(call, status, &text, 1).map(|_| ()),
            Attempt::Failed(detail) => Err(ApiError {
                kind: ApiErrorKind::Network,
                endpoint: Some(endpoint),
                status: None,
                errors: Vec::new(),
                detail: self.scrub(&detail, &call.secret_refs()),
                tries: 1,
            }),
        }
    }

    /// A raw-body POST with the read token whose reply matters only as a status (the
    /// Analytics Engine SQL API answers rows, not the envelope). Sent once: a check, never
    /// retried in a loop.
    ///
    /// # Errors
    /// As [`Client::call_page`]: 401 `InvalidToken`, 403 `MissingPermission(None)`;
    /// `Usage` for any other kind of call.
    pub fn status_only(&self, call: &Call) -> Result<(), ApiError> {
        let endpoint = call.endpoint;
        let spec = endpoint.spec();
        let bearer = match (&call.stats_token, &call.upload_jwt) {
            (Some(t), None) if spec.auth == Auth::StatsRead => t.expose(),
            _ => {
                return Err(ApiError::usage(
                    Some(endpoint),
                    format!("wrong credentials for {}", spec.path),
                ));
            }
        };
        if spec.method != Method::Post || !matches!(call.body, Body::Raw { .. }) {
            return Err(ApiError::usage(
                Some(endpoint),
                format!("{} is not a raw POST", spec.path),
            ));
        }
        let url = self.url(call, &[])?;
        match self.attempt(call, &url, bearer) {
            Attempt::Reply(status, ..) if (200..300).contains(&status) => Ok(()),
            // Never a success outside 2xx, so this is always the classified error.
            Attempt::Reply(status, text, _) => self.envelope(call, status, &text, 1).map(|_| ()),
            Attempt::Failed(detail) => Err(ApiError {
                kind: ApiErrorKind::Network,
                endpoint: Some(endpoint),
                status: None,
                errors: Vec::new(),
                detail: self.scrub(&detail, &call.secret_refs()),
                tries: 1,
            }),
        }
    }

    pub(super) fn attempt_object<W: IoWrite>(
        &self,
        url: &str,
        max_bytes: u64,
        open: &dyn Fn() -> std::io::Result<W>,
    ) -> ObjectAttempt<W> {
        let sent = self
            .agent
            .get(url)
            .config()
            .timeout_global(None)
            .timeout_per_read(Some(TRANSFER_STALL))
            .build()
            .header("Authorization", &format!("Bearer {}", self.token.expose()))
            .call();
        let resp = match sent {
            Ok(r) => r,
            Err(e) => return ObjectAttempt::Failed(e.to_string()),
        };
        let status = resp.status().as_u16();
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim_start_matches("W/").trim_matches('"').to_string());
        let after = retry_after(resp.headers());
        if status != 200 {
            // Error replies are small envelopes.
            return match resp
                .into_body()
                .with_config()
                .limit(64 * 1024)
                .read_to_string()
            {
                Ok(text) => ObjectAttempt::Reply(status, text, etag, None, after),
                Err(e) => ObjectAttempt::Failed(format!("reading the reply: {e}")),
            };
        }
        let mut sink = match open() {
            Ok(w) => w,
            Err(e) => return ObjectAttempt::Sink(e),
        };
        let mut body = resp.into_body();
        let mut reader = body
            .with_config()
            .limit(max_bytes.saturating_add(1))
            .reader();
        let mut chunk = vec![0u8; 256 * 1024];
        let mut total: u64 = 0;
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    total += n as u64;
                    // Past the cap: a retry would only read the same too-big body again.
                    if total > max_bytes {
                        return ObjectAttempt::TooBig;
                    }
                    if let Err(e) = sink.write_all(&chunk[..n]) {
                        return ObjectAttempt::Sink(e);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return ObjectAttempt::Failed(format!("reading the reply: {e}")),
            }
        }
        ObjectAttempt::Reply(status, String::new(), etag, Some(sink), None)
    }
}
