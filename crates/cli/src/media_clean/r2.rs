//! The R2 calls of `blog media clean`, through Cloudflare's REST API as every `blog` command
//! makes them. The REST API has no HEAD: [`head`] lists the one key as a prefix, which answers
//! the same size, etag and upload time.

use crate::cloudflare::{ApiError, Call, Client, Endpoint, ObjectError};
use crate::deploy::Site;
use serde_json::Value;

/// What a HEAD tells of an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub size: u64,
    /// R2's etag without quotes (the MD5 in hex for a single-part put); `None` if not listed.
    pub etag: Option<String>,
    /// `last_modified`, ISO 8601 UTC, as R2 lists it.
    pub modified: Option<String>,
}

fn object(site: &Site, endpoint: Endpoint, key: &str) -> Call {
    Call::new(endpoint)
        .param("bucket_name", site.bucket.clone())
        .param("object_key", key.to_string())
}

/// The object's bytes, or `None` when it does not exist. More than `max` bytes is an error.
///
/// # Errors
/// The API's error.
pub fn get(client: &Client, site: &Site, key: &str, max: u64) -> Result<Option<Vec<u8>>, ApiError> {
    client
        .get_object_into(&object(site, Endpoint::R2ObjectGet, key), max, &|| {
            Ok(Vec::new())
        })
        .map(|got| got.map(|(bytes, _)| bytes))
        .map_err(ObjectError::api)
}

/// Writes `body` at `key` with its content type.
///
/// # Errors
/// The API's error.
pub fn put(
    client: &Client,
    site: &Site,
    key: &str,
    body: Vec<u8>,
    mime: &str,
) -> Result<(), ApiError> {
    client.put_object(&object(site, Endpoint::R2ObjectPut, key).raw(mime, body))
}

/// Deletes `key` (absent or not).
///
/// # Errors
/// The API's error.
pub fn delete(client: &Client, site: &Site, key: &str) -> Result<(), ApiError> {
    client
        .call(&object(site, Endpoint::R2ObjectDelete, key))
        .map(drop)
}

/// The object at exactly `key`, or `None`: one list call with `key` as the prefix.
///
/// # Errors
/// The API's error.
pub fn head(client: &Client, site: &Site, key: &str) -> Result<Option<Head>, ApiError> {
    let call = Call::new(Endpoint::R2ObjectList)
        .param("bucket_name", site.bucket.clone())
        .query("prefix", key.to_string());
    let (page, _) = client.call_page(&call)?;
    Ok(page
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o.get("key").and_then(Value::as_str) == Some(key))
        .and_then(head_of))
}

/// Every object under `prefix`, as listed (`key`, `size`, `etag`, `last_modified`).
///
/// # Errors
/// The API's error.
pub fn list(client: &Client, site: &Site, prefix: &str) -> Result<Vec<Value>, ApiError> {
    client.call_all(
        &Call::new(Endpoint::R2ObjectList)
            .param("bucket_name", site.bucket.clone())
            .query("prefix", prefix.to_string()),
        1000,
        None,
    )
}

/// A listed object's [`Head`]; `None` without a size.
#[must_use]
pub fn head_of(o: &Value) -> Option<Head> {
    Some(Head {
        size: o.get("size")?.as_u64()?,
        etag: o
            .get("etag")
            .and_then(Value::as_str)
            .map(|e| e.trim_matches('"').to_string()),
        modified: o
            .get("last_modified")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}
