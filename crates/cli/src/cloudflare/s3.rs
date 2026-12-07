//! R2's S3-compatible API, used only where the REST API stops: one REST object PUT takes at
//! most 300 MiB (measured 2026-12-07 on a real bucket: 314,572,800 bytes -> 200, one byte more
//! -> 413), so `blog restore --media` sends a bigger object here as a multipart upload.
//!
//! Credentials come from the same API token (<https://developers.cloudflare.com/r2/api/tokens/>):
//! the access key id is the token's id (from the verify call), the secret access key is the
//! lowercase hex SHA-256 of the token value. Requests are signed with AWS Signature Version 4
//! (<https://docs.aws.amazon.com/AmazonS3/latest/API/sig-v4-header-based-auth.html>), region
//! `auto`, path-style `/<bucket>/<key>`. These calls are not rows of the endpoint table: another
//! host and another signature, but the same permission (`Workers R2 Storage | Edit`) the
//! table already asks the token for.

use super::client::{
    ApiError, ApiErrorKind, Call, Client, TRANSFER_STALL, backoff, retry_after, retry_wait,
};
use super::endpoint::Endpoint;
use super::token::ApiToken;
use plumblog_auth::base64url::hex;
use plumblog_auth::device::hmac_sha256;
use plumblog_auth::sha256::sha256;
use serde_json::Value;
use std::fmt::{self, Write as _};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The largest body the REST object PUT accepts (300 MiB, measured).
pub const REST_PUT_MAX: u64 = 300 * 1024 * 1024;
/// Part size of an upload in parts: 80 parts for the 5 GiB cap, far under S3's 10,000, and R2
/// wants every part but the last the same size.
pub const PART_SIZE: u64 = 64 * 1024 * 1024;
/// Where the S3 API sits under a loopback test base.
pub const LOCAL_PREFIX: &str = "/r2-s3";
const REGION: &str = "auto";
const SERVICE: &str = "s3";
const MAX_PARTS: u64 = 10_000;
/// Tries per part: a part is idempotent (the same number again replaces it).
const PART_TRIES: u32 = 3;
/// Characters of an error reply kept, after scrubbing.
const EXCERPT_CHARS: usize = 300;
/// Parts are sent as `UNSIGNED-PAYLOAD`: hashing a 64 MiB part before sending it would read
/// the file twice; TLS protects the bytes in transit and the caller reads the whole object
/// back and compares its SHA-256 with the backup's after the upload.
const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";

/// S3 credentials derived from the API token. Never printed.
pub struct Keys {
    access_key: String,
    secret: ApiToken,
}

impl fmt::Debug for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keys")
            .field("access_key", &self.access_key)
            .finish_non_exhaustive()
    }
}

impl Keys {
    /// From a token id and the token value, as Cloudflare documents the derivation.
    ///
    /// # Errors
    /// `Malformed` if `id` is not id-like.
    pub fn derive(id: &str, token: &ApiToken) -> Result<Self, ApiError> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(malformed(
                Some(Endpoint::UserTokenVerify),
                "the verify reply has no usable token id",
            ));
        }
        let secret = ApiToken::new(hex(&sha256(token.expose().as_bytes())))
            .map_err(|_| ApiError::usage(None, "deriving the S3 secret"))?;
        Ok(Self {
            access_key: id.to_string(),
            secret,
        })
    }
}

fn malformed(endpoint: Option<Endpoint>, detail: &str) -> ApiError {
    ApiError {
        kind: ApiErrorKind::Malformed,
        ..ApiError::usage(endpoint, detail)
    }
}

/// The token's S3 credentials: its id from the verify call (user tokens at
/// `/user/tokens/verify`, account-owned ones under their account, as `token::verify` does).
///
/// # Errors
/// The verify call's [`ApiError`], or `Malformed` if its reply has no id.
pub fn keys(client: &Client) -> Result<Keys, ApiError> {
    let result = match client.call(&Call::new(Endpoint::UserTokenVerify)) {
        Ok(r) => r,
        Err(e) if e.kind == ApiErrorKind::InvalidToken => {
            client.call(&Call::new(Endpoint::AccountTokenVerify))?
        }
        Err(e) => return Err(e),
    };
    let id = result.get("id").and_then(Value::as_str).unwrap_or("");
    Keys::derive(id, client.token())
}

/// Signature Version 4 `UriEncode`: everything but `A-Za-z0-9-_.~` as `%XX`; `/` kept in a path.
#[must_use]
pub fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || (keep_slash && b == b'/') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The canonical query string: each name and value encoded, sorted, `name=value` joined by `&`.
/// Sent as-is, so the wire and the signature always agree.
#[must_use]
pub fn canonical_query(pairs: &[(&str, &str)]) -> String {
    let mut enc: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (uri_encode(k, false), uri_encode(v, false)))
        .collect();
    enc.sort();
    enc.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// What the signature covers. `headers`: lower-case names, sorted, each signed.
#[derive(Debug)]
pub struct Canonical<'a> {
    pub method: &'a str,
    /// Already encoded (see [`uri_encode`]).
    pub uri: &'a str,
    /// Already canonical (see [`canonical_query`]).
    pub query: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    /// Hex SHA-256 of the body, or `UNSIGNED-PAYLOAD`.
    pub payload_hash: &'a str,
}

impl Canonical<'_> {
    fn signed_headers(&self) -> String {
        self.headers
            .iter()
            .map(|(n, _)| *n)
            .collect::<Vec<_>>()
            .join(";")
    }

    fn request(&self) -> String {
        let mut headers = String::new();
        for (n, v) in self.headers {
            // Trimmed, inner runs of spaces collapsed to one.
            let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
            let _ = writeln!(headers, "{n}:{v}");
        }
        format!(
            "{}\n{}\n{}\n{headers}\n{}\n{}",
            self.method,
            self.uri,
            self.query,
            self.signed_headers(),
            self.payload_hash
        )
    }
}

/// The hex Signature Version 4 signature of `req` at `amz_date` (`YYYYMMDDTHHMMSSZ`).
#[must_use]
pub fn signature(
    secret: &str,
    amz_date: &str,
    region: &str,
    service: &str,
    req: &Canonical,
) -> String {
    let date = amz_date.get(..8).unwrap_or(amz_date);
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex(&sha256(req.request().as_bytes()))
    );
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    hex(&hmac_sha256(&k_signing, to_sign.as_bytes()))
}

/// The `Authorization` header value for `req`.
#[must_use]
pub fn authorization(
    access_key: &str,
    secret: &str,
    amz_date: &str,
    region: &str,
    service: &str,
    req: &Canonical,
) -> String {
    let date = amz_date.get(..8).unwrap_or(amz_date);
    format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{date}/{region}/{service}/aws4_request, \
         SignedHeaders={}, Signature={}",
        req.signed_headers(),
        signature(secret, amz_date, region, service, req)
    )
}

/// `YYYYMMDDTHHMMSSZ` for `secs` since the epoch, UTC.
#[must_use]
pub fn amz_date(secs: i64) -> String {
    let (y, m, d) = plumblog_model::zone::civil_utc(secs);
    let t = secs.rem_euclid(86_400);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

fn now_amz() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    amz_date(secs)
}

/// Which call of an upload in parts failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Reading the token's id to derive the S3 credentials.
    Keys,
    Create,
    Part {
        number: u64,
        count: u64,
    },
    Complete,
}

/// A failed upload in parts. `detail` is scrubbed of the token and the derived secret.
#[derive(Debug)]
pub struct PartsError {
    pub step: Step,
    pub status: Option<u16>,
    /// HTTP status, S3's error code and message, or the transport error. Not translated.
    pub detail: String,
    /// R2 refused the credentials (401 or 403): a re-run with the same token will not help.
    pub denied: bool,
    /// The unfinished upload could not be cancelled: why.
    pub abort_failed: Option<String>,
}

impl fmt::Display for PartsError {
    /// Language-free, for logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "s3 {:?}: {}", self.step, self.detail)?;
        if let Some(a) = &self.abort_failed {
            write!(f, "; abort failed: {a}")?;
        }
        Ok(())
    }
}

struct Reply {
    status: u16,
    after: Option<Duration>,
    etag: Option<String>,
    body: String,
}

/// The text between `<tag>` and `</tag>`, XML entities decoded.
fn xml_text(body: &str, tag: &str) -> Option<String> {
    let start = body.find(&format!("<{tag}>"))? + tag.len() + 2;
    let len = body[start..].find(&format!("</{tag}>"))?;
    Some(
        body[start..start + len]
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// One object's upload in parts.
struct Upload<'a> {
    client: &'a Client,
    keys: &'a Keys,
    /// `scheme://authority`.
    origin: String,
    host: String,
    /// Encoded path: the test prefix (empty on Cloudflare), then `/<bucket>/<key>`.
    uri: String,
}

enum Body<'b> {
    Empty,
    Bytes(&'b [u8]),
    /// `len` bytes of the file from its current position.
    File(&'b mut fs::File, u64),
}

impl Upload<'_> {
    fn scrub(&self, text: &str) -> String {
        self.client.scrub(text, &[&self.keys.secret])
    }

    fn send(
        &self,
        method: &str,
        query: &[(&str, &str)],
        extra: &[(&str, &str)],
        body: Body,
    ) -> Result<Reply, String> {
        let query = canonical_query(query);
        let date = now_amz();
        let payload = match &body {
            Body::Empty => hex(&sha256(b"")),
            Body::Bytes(b) => hex(&sha256(b)),
            Body::File(..) => UNSIGNED_PAYLOAD.to_string(),
        };
        let mut headers: Vec<(&str, &str)> = vec![
            ("host", &self.host),
            ("x-amz-content-sha256", &payload),
            ("x-amz-date", &date),
        ];
        headers.extend_from_slice(extra);
        headers.sort_unstable();
        let req = Canonical {
            method,
            uri: &self.uri,
            query: &query,
            headers: &headers,
            payload_hash: &payload,
        };
        let auth = authorization(
            &self.keys.access_key,
            self.keys.secret.expose(),
            &date,
            REGION,
            SERVICE,
            &req,
        );
        let url = format!("{}{}?{query}", self.origin, self.uri);
        let agent = self.client.agent();
        let add = |mut r: ureq::RequestBuilder<ureq::typestate::WithBody>| {
            for (n, v) in &headers {
                if *n != "host" {
                    r = r.header(*n, *v);
                }
            }
            r.header("Authorization", &auth)
        };
        let sent = match (method, body) {
            ("DELETE", _) => {
                let mut r = agent.delete(&url);
                for (n, v) in &headers {
                    if *n != "host" {
                        r = r.header(*n, *v);
                    }
                }
                r.header("Authorization", &auth).call()
            }
            ("PUT", Body::File(file, len)) => {
                let mut part = Read::take(file, len);
                add(agent.put(&url))
                    .header("Content-Length", &len.to_string())
                    .config()
                    .timeout_global(None)
                    .timeout_per_read(Some(TRANSFER_STALL))
                    .timeout_per_write(Some(TRANSFER_STALL))
                    .build()
                    .send(ureq::SendBody::from_reader(&mut part))
            }
            (_, Body::Bytes(b)) => add(agent.post(&url)).send(b),
            (_, _) => add(agent.post(&url)).send_empty(),
        };
        let resp = sent.map_err(|e| self.scrub(&e.to_string()))?;
        let status = resp.status().as_u16();
        let after = retry_after(resp.headers());
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let body = resp
            .into_body()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()
            .map_err(|e| self.scrub(&format!("reading the reply: {e}")))?;
        Ok(Reply {
            status,
            after,
            etag,
            body,
        })
    }

    /// `HTTP 403; AccessDenied: Access Denied`, or an excerpt of a reply that is not S3's XML.
    fn describe(&self, r: &Reply) -> String {
        let code = xml_text(&r.body, "Code");
        let message = xml_text(&r.body, "Message");
        let what = match (code, message) {
            (Some(c), Some(m)) => format!("{c}: {m}"),
            (Some(c), None) => c,
            _ => {
                let excerpt: String = r.body.chars().take(EXCERPT_CHARS).collect();
                format!("{excerpt:?}")
            }
        };
        self.scrub(&format!("HTTP {}; {what}", r.status))
    }

    fn failed(&self, step: Step, r: &Reply) -> PartsError {
        PartsError {
            step,
            status: Some(r.status),
            detail: self.describe(r),
            denied: matches!(r.status, 401 | 403),
            abort_failed: None,
        }
    }

    fn create(&self, mime: &str) -> Result<String, PartsError> {
        let fail = |status, detail| PartsError {
            step: Step::Create,
            status,
            detail,
            denied: false,
            abort_failed: None,
        };
        let r = self
            .send(
                "POST",
                &[("uploads", "")],
                &[("content-type", mime)],
                Body::Empty,
            )
            .map_err(|d| fail(None, d))?;
        if r.status != 200 {
            return Err(self.failed(Step::Create, &r));
        }
        xml_text(&r.body, "UploadId")
            .filter(|id| !id.is_empty())
            .ok_or_else(|| fail(Some(200), "the reply has no UploadId".to_string()))
    }

    fn part(
        &self,
        id: &str,
        path: &Path,
        number: u64,
        count: u64,
        offset: u64,
        len: u64,
    ) -> Result<String, PartsError> {
        let step = Step::Part { number, count };
        let n = number.to_string();
        let mut tries = 0;
        loop {
            tries += 1;
            let outcome = fs::File::open(path)
                .and_then(|mut f| f.seek(SeekFrom::Start(offset)).map(|_| f))
                .map_err(|e| format!("reading the file to send: {e}"))
                .and_then(|mut f| {
                    self.send(
                        "PUT",
                        &[("partNumber", &n), ("uploadId", id)],
                        &[],
                        Body::File(&mut f, len),
                    )
                });
            let base = backoff(self.client.retry_delay(), tries);
            let wait = match &outcome {
                Ok(r) => retry_wait(r.status, r.after, base),
                Err(_) => Some(base),
            };
            if tries < PART_TRIES
                && let Some(wait) = wait
            {
                sleep(wait);
                continue;
            }
            return match outcome {
                Ok(r) if r.status == 200 => {
                    r.etag.filter(|e| !e.is_empty()).ok_or_else(|| PartsError {
                        step,
                        status: Some(200),
                        detail: "the reply has no ETag".to_string(),
                        denied: false,
                        abort_failed: None,
                    })
                }
                Ok(r) => Err(self.failed(step, &r)),
                Err(detail) => Err(PartsError {
                    step,
                    status: None,
                    detail: format!("{detail} (tried {tries} times)"),
                    denied: false,
                    abort_failed: None,
                }),
            };
        }
    }

    fn complete(&self, id: &str, etags: &[String]) -> Result<(), PartsError> {
        let mut xml = String::from("<CompleteMultipartUpload>");
        for (i, etag) in etags.iter().enumerate() {
            let _ = write!(
                xml,
                "<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>",
                i + 1,
                xml_escape(etag)
            );
        }
        xml.push_str("</CompleteMultipartUpload>");
        let r = self
            .send(
                "POST",
                &[("uploadId", id)],
                &[("content-type", "application/xml")],
                Body::Bytes(xml.as_bytes()),
            )
            .map_err(|detail| PartsError {
                step: Step::Complete,
                status: None,
                detail,
                denied: false,
                abort_failed: None,
            })?;
        // S3 may answer 200 and still fail, with an <Error> body.
        if r.status != 200 || r.body.contains("<Error>") {
            return Err(self.failed(Step::Complete, &r));
        }
        Ok(())
    }

    /// Cancels the upload so R2 keeps no parts; `Err` says why it could not.
    fn abort(&self, id: &str) -> Result<(), String> {
        let r = self.send("DELETE", &[("uploadId", id)], &[], Body::Empty)?;
        // 404 NoSuchUpload: already finished or gone, nothing is left to cancel.
        if (200..300).contains(&r.status) || r.status == 404 {
            Ok(())
        } else {
            Err(self.describe(&r))
        }
    }
}

/// Puts the `size`-byte file at `path` into `bucket` under `key` as a multipart upload with
/// parts of the client's part size (see [`Client::set_r2_parts`]), each streamed from the file
/// with its exact `Content-Length`. Any failure after the upload starts cancels it.
/// `on_part(number, count)` runs after each part is stored.
///
/// # Errors
/// [`PartsError`] naming the failed step.
#[allow(clippy::too_many_arguments)]
pub fn put_in_parts(
    client: &Client,
    keys: &Keys,
    bucket: &str,
    key: &str,
    mime: &str,
    path: &Path,
    size: u64,
    on_part: &mut dyn FnMut(u64, u64),
) -> Result<(), PartsError> {
    let usage = |detail: String| PartsError {
        step: Step::Create,
        status: None,
        detail,
        denied: false,
        abort_failed: None,
    };
    if key.is_empty()
        || key
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
        || bucket.is_empty()
        || !bucket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(usage(format!("refusing bucket {bucket:?} or key {key:?}")));
    }
    let part = client.r2_parts().1;
    let count = size.div_ceil(part).max(1);
    if count > MAX_PARTS {
        return Err(usage(format!("{count} parts is over S3's {MAX_PARTS}")));
    }
    let base = client.s3_base().map_err(|e| usage(e.to_string()))?;
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", &base));
    let (host, prefix) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let up = Upload {
        client,
        keys,
        origin: format!("{scheme}://{host}"),
        host: host.to_string(),
        uri: format!("{prefix}/{bucket}/{}", uri_encode(key, true)),
    };
    let id = up.create(mime)?;
    let mut etags = Vec::new();
    let mut result = Ok(());
    for number in 1..=count {
        let offset = (number - 1) * part;
        let len = part.min(size - offset);
        match up.part(&id, path, number, count, offset, len) {
            Ok(etag) => {
                etags.push(etag);
                on_part(number, count);
            }
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }
    if result.is_ok() {
        result = up.complete(&id, &etags);
    }
    result.map_err(|mut e| {
        e.abort_failed = up.abort(&id).err();
        e
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AK: &str = "AKIAIOSFODNN7EXAMPLE";
    const SK: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
    const DATE: &str = "20130524T000000Z";
    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const HOST: &str = "examplebucket.s3.amazonaws.com";

    fn sign(
        method: &str,
        uri: &str,
        query: &str,
        headers: &[(&str, &str)],
        payload: &str,
    ) -> String {
        authorization(
            AK,
            SK,
            DATE,
            "us-east-1",
            "s3",
            &Canonical {
                method,
                uri,
                query,
                headers,
                payload_hash: payload,
            },
        )
    }

    // The four examples of AWS's "Signature Calculations for the Authorization Header:
    // Transferring Payload in a Single Chunk" (Amazon S3 API reference, sig-v4-header-based-auth).
    #[test]
    fn matches_aws_s3_get_object_example() {
        let a = sign(
            "GET",
            "/test.txt",
            "",
            &[
                ("host", HOST),
                ("range", "bytes=0-9"),
                ("x-amz-content-sha256", EMPTY),
                ("x-amz-date", DATE),
            ],
            EMPTY,
        );
        assert_eq!(
            a,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
             Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn matches_aws_s3_put_object_example() {
        let body = "Welcome to Amazon S3.";
        let payload = hex(&sha256(body.as_bytes()));
        assert_eq!(
            payload,
            "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072"
        );
        let uri = format!("/{}", uri_encode("test$file.text", true));
        assert_eq!(uri, "/test%24file.text");
        let a = sign(
            "PUT",
            &uri,
            "",
            &[
                ("date", "Fri, 24 May 2013 00:00:00 GMT"),
                ("host", HOST),
                ("x-amz-content-sha256", &payload),
                ("x-amz-date", DATE),
                ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
            ],
            &payload,
        );
        assert!(
            a.ends_with(
                "Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
            ),
            "{a}"
        );
    }

    #[test]
    fn matches_aws_s3_get_lifecycle_and_list_examples() {
        let headers = [
            ("host", HOST),
            ("x-amz-content-sha256", EMPTY),
            ("x-amz-date", DATE),
        ];
        let a = sign(
            "GET",
            "/",
            &canonical_query(&[("lifecycle", "")]),
            &headers,
            EMPTY,
        );
        assert!(
            a.ends_with(
                "Signature=fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"
            ),
            "{a}"
        );
        let q = canonical_query(&[("prefix", "J"), ("max-keys", "2")]);
        assert_eq!(q, "max-keys=2&prefix=J");
        let a = sign("GET", "/", &q, &headers, EMPTY);
        assert!(
            a.ends_with(
                "Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
            ),
            "{a}"
        );
    }

    #[test]
    fn encoding_and_dates() {
        assert_eq!(
            uri_encode("media/AbC_-.~/a b+\u{e9}", true),
            "media/AbC_-.~/a%20b%2B%C3%A9"
        );
        assert_eq!(uri_encode("a/b", false), "a%2Fb");
        assert_eq!(amz_date(1_369_353_600), DATE);
        assert_eq!(amz_date(1_790_000_100), "20260921T141500Z");
        assert_eq!(
            xml_text("<R><UploadId>a&amp;b</UploadId></R>", "UploadId").as_deref(),
            Some("a&b")
        );
    }

    #[test]
    fn keys_hide_the_secret_and_follow_the_documented_derivation() {
        let token = ApiToken::new("tok_value").unwrap();
        let k = Keys::derive("abc123", &token).unwrap();
        assert_eq!(k.secret.expose(), hex(&sha256(b"tok_value")));
        assert!(!format!("{k:?}").contains(k.secret.expose()));
        assert!(Keys::derive("", &token).is_err());
        assert!(Keys::derive("a/b", &token).is_err());
    }
}
