//! The latest release from GitHub: its tag, date and notes from the API, and the files the
//! gate needs (`SHA256SUMS`, its `.minisig`, the update pack's index), kept as one JSON object
//! in R2 for [`CACHE_MS`] so the admin's status page does not ask GitHub on every visit. Nothing
//! here is trusted: [`super::verify`] checks it all on every use.

use plumblog_release::pack::{self, MAX_INDEX_BYTES};
use plumblog_release::sums::{self, Sums};
use plumblog_release::{Version, update::STATE_PREFIX};
use serde_json::{Value, json};
use worker::Bucket;

use super::config::Bases;
use super::fetch::{self, FetchError, USER_AGENT};

/// How long a fetched answer is reused (the contract's 15 minutes).
pub const CACHE_MS: i64 = 15 * 60 * 1000;
/// The API's answer for one release: notes are a CHANGELOG section, far below this.
const MAX_API_BYTES: usize = 1024 * 1024;
/// A `.minisig` is four short lines.
const MAX_MINISIG_BYTES: usize = 4096;
pub const SUMS_NAME: &str = "SHA256SUMS";
pub const MINISIG_NAME: &str = "SHA256SUMS.minisig";

/// The cache object's key.
#[must_use]
pub fn cache_key() -> String {
    format!("{STATE_PREFIX}latest.json")
}

/// The latest published release, unverified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// ms since the epoch (0 when GitHub gave none or an unreadable one).
    pub published_at: i64,
    /// The release notes, Markdown.
    pub body: String,
    /// `None`: the release has no such file (an older release, or not one of ours).
    pub sums: Option<String>,
    pub minisig: Option<String>,
    pub index: Option<Vec<u8>>,
}

/// Why GitHub gave no usable answer (the status page's `github_unreachable`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreachable(pub String);

impl From<FetchError> for Unreachable {
    fn from(e: FetchError) -> Self {
        Self(e.to_string())
    }
}

/// The latest release (`None`: the repository has none), from the cache unless `refresh` or
/// it is older than [`CACHE_MS`]. A cache that cannot be read or written only costs a fetch
/// (logged).
///
/// # Errors
/// [`Unreachable`] when GitHub does not answer as expected.
pub async fn latest(
    bucket: &Bucket,
    bases: &Bases,
    now: i64,
    refresh: bool,
    log: &str,
) -> Result<Option<Release>, Unreachable> {
    if !refresh && let Some(cached) = read_cache(bucket, now, log).await {
        return Ok(cached);
    }
    let fresh = fetch_latest(bases).await?;
    let doc = json!({"fetched_at": now, "release": fresh.as_ref().map(to_json)});
    if let Err(e) = bucket.put(cache_key(), doc.to_string()).execute().await {
        worker::console_error!("{log} update: release cache not written: {e}");
    }
    Ok(fresh)
}

async fn read_cache(bucket: &Bucket, now: i64, log: &str) -> Option<Option<Release>> {
    let text = match bucket.get(cache_key()).execute().await {
        Ok(Some(o)) => o.body()?.text().await.ok()?,
        Ok(None) => return None,
        Err(e) => {
            worker::console_error!("{log} update: release cache not read: {e}");
            return None;
        }
    };
    let doc: Value = serde_json::from_str(&text).ok()?;
    let at = doc.get("fetched_at")?.as_i64()?;
    if now.saturating_sub(at) >= CACHE_MS || at > now {
        return None;
    }
    match doc.get("release")? {
        Value::Null => Some(None),
        r => from_json(r).map(Some),
    }
}

fn to_json(r: &Release) -> Value {
    json!({
        "version": r.version.to_string(),
        "published_at": r.published_at,
        "body": r.body,
        "sums": r.sums,
        "minisig": r.minisig,
        "index": r.index.as_ref().map(|b| String::from_utf8_lossy(b).into_owned()),
    })
}

fn from_json(v: &Value) -> Option<Release> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(Release {
        version: Version::parse(v.get("version")?.as_str()?)?,
        published_at: v.get("published_at")?.as_i64()?,
        body: s("body")?,
        sums: s("sums"),
        minisig: s("minisig"),
        index: s("index").map(String::into_bytes),
    })
}

async fn fetch_latest(bases: &Bases) -> Result<Option<Release>, Unreachable> {
    let url = format!("{}/releases/latest", bases.github_api);
    let headers = [
        ("user-agent", USER_AGENT),
        ("accept", "application/vnd.github+json"),
    ];
    let res = fetch::send("GET", &url, &headers, None).await?;
    match res.status() {
        200 => {}
        404 => return Ok(None),
        s => return Err(Unreachable(format!("releases/latest: HTTP {s}"))),
    }
    let doc: Value = serde_json::from_slice(&fetch::bytes(&res, MAX_API_BYTES).await?)
        .map_err(|e| Unreachable(format!("releases/latest: {e}")))?;
    let tag = doc.get("tag_name").and_then(Value::as_str).unwrap_or("");
    // A tag that is not vX.Y.Z is not a plumblog release: nothing to offer.
    let Some(version) = Version::parse(tag).filter(|_| tag.starts_with('v')) else {
        return Ok(None);
    };
    let published_at = doc
        .get("published_at")
        .and_then(Value::as_str)
        .map_or(0.0, worker::js_sys::Date::parse);
    let body = doc.get("body").and_then(Value::as_str).unwrap_or("");
    let sums = file(bases, version, SUMS_NAME, sums::MAX_BYTES).await?;
    let minisig = file(bases, version, MINISIG_NAME, MAX_MINISIG_BYTES).await?;
    let index_name = pack::index_name(version);
    let lists_index = sums
        .as_deref()
        .and_then(|t| Sums::parse(&String::from_utf8_lossy(t)).ok())
        .is_some_and(|s| s.get(&index_name).is_some());
    let index = if lists_index {
        file(bases, version, &index_name, MAX_INDEX_BYTES).await?
    } else {
        None
    };
    let text = |b: Option<Vec<u8>>| b.map(|b| String::from_utf8_lossy(&b).into_owned());
    Ok(Some(Release {
        version,
        published_at: ms(published_at),
        body: body.to_owned(),
        sums: text(sums),
        minisig: text(minisig),
        index,
    }))
}

/// `Date.parse`'s answer as ms: `NaN` (an unreadable date) is 0; any real date fits.
#[allow(clippy::cast_possible_truncation)]
fn ms(parsed: f64) -> i64 {
    if parsed.is_finite() { parsed as i64 } else { 0 }
}

/// A release file; `None` when the release has no file of that name (404).
async fn file(
    bases: &Bases,
    version: Version,
    name: &str,
    max: usize,
) -> Result<Option<Vec<u8>>, Unreachable> {
    let url = format!("{}/{}/{name}", bases.github_download, version.tag());
    let res = fetch::download(bases, &url).await?;
    match res.status() {
        200 => Ok(Some(fetch::bytes(&res, max).await?)),
        404 => Ok(None),
        s => Err(Unreachable(format!("{name}: HTTP {s}"))),
    }
}
