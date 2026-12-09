//! Reads an update index (`{"id": "<author>/<name>", "versions": [<offer>...]}`, decision
//! 2026-12-08-package-updates) into raw offers; `plumblog_model::package_index::pick` judges them.
//! A document that is not this shape is refused whole; one malformed offer is only skipped, so a
//! publisher's one bad entry does not hide the good ones.

use plumblog_model::package_index::{MAX_OFFERS, RawOffer};
use serde_json::{Map, Value};

/// Why a whole index was refused; a machine code for the log and the cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexError {
    /// Not a JSON object.
    Json,
    /// `id` is missing or is not this package's id.
    Id,
    /// `versions` is missing or not a list.
    Versions,
    /// `versions` has more than `MAX_OFFERS` entries.
    TooMany,
}

impl IndexError {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Json => "index_json",
            Self::Id => "index_id",
            Self::Versions => "index_versions",
            Self::TooMany => "index_too_many",
        }
    }
}

/// The offers that have the right shape, and the positions of those that do not.
#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    pub offers: Vec<RawOffer>,
    pub bad: Vec<usize>,
}

/// An optional text field: absent or null is `None`; any other type is a shape error.
fn optional_text(o: &Map<String, Value>, key: &str) -> Result<Option<String>, ()> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(()),
    }
}

fn offer(v: &Value) -> Option<RawOffer> {
    let o = v.as_object()?;
    let text = |k: &str| o.get(k)?.as_str().map(str::to_owned);
    let api = o.get("api")?.as_object()?;
    let bound = |k: &str| u32::try_from(api.get(k)?.as_u64()?).ok();
    Some(RawOffer {
        version: text("version")?,
        url: text("url")?,
        sha256: text("sha256")?,
        size: o.get("size")?.as_u64()?,
        api_min: bound("min")?,
        api_max: bound("max")?,
        min_from: optional_text(o, "min_from").ok()?,
        changelog: optional_text(o, "changelog").ok()?.unwrap_or_default(),
    })
}

/// Reads the index `bytes` of package `id`.
///
/// # Errors
/// The first rule the document as a whole breaks.
pub fn parse(bytes: &[u8], id: &str) -> Result<Parsed, IndexError> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| IndexError::Json)?;
    let doc = doc.as_object().ok_or(IndexError::Json)?;
    if doc.get("id").and_then(Value::as_str) != Some(id) {
        return Err(IndexError::Id);
    }
    let list = doc
        .get("versions")
        .and_then(Value::as_array)
        .ok_or(IndexError::Versions)?;
    if list.len() > MAX_OFFERS {
        return Err(IndexError::TooMany);
    }
    let mut parsed = Parsed {
        offers: Vec::new(),
        bad: Vec::new(),
    };
    for (i, v) in list.iter().enumerate() {
        match offer(v) {
            Some(o) => parsed.offers.push(o),
            None => parsed.bad.push(i),
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Documents and what the reader makes of them (the model's tests/package-index-docs.json).
    #[test]
    fn shared_documents() {
        let all: Value =
            serde_json::from_str(include_str!("../../../model/tests/package-index-docs.json"))
                .unwrap();
        let cases = all["cases"].as_array().unwrap();
        assert!(cases.len() >= 12);
        for c in cases {
            let name = c["name"].as_str().unwrap();
            let bytes = c["raw"]
                .as_str()
                .map_or_else(|| c["doc"].to_string(), str::to_owned);
            let got = parse(bytes.as_bytes(), c["id"].as_str().unwrap());
            let want = &c["expect"];
            match (&got, want["error"].as_str()) {
                (Err(e), Some(code)) => assert_eq!(e.code(), code, "{name}"),
                (Ok(p), None) => {
                    let versions: Vec<&str> = p.offers.iter().map(|o| o.version.as_str()).collect();
                    let want_versions: Vec<&str> = want["offers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_str().unwrap())
                        .collect();
                    assert_eq!(versions, want_versions, "{name}: offers");
                    let bad: Vec<u64> = p.bad.iter().map(|i| *i as u64).collect();
                    let want_bad: Vec<u64> = want["bad"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_u64().unwrap())
                        .collect();
                    assert_eq!(bad, want_bad, "{name}: bad");
                }
                _ => panic!("{name}: got {got:?}, want {want}"),
            }
        }
    }

    /// The model's own shared offers read through this parser, so the two sides share a shape.
    #[test]
    fn the_shared_offers_all_have_the_right_shape() {
        let all: Value = serde_json::from_str(include_str!(
            "../../../model/tests/package-index-cases.json"
        ))
        .unwrap();
        for c in all["cases"].as_array().unwrap() {
            let doc = serde_json::json!({"id": "a/b", "versions": c["offers"]});
            let got = parse(doc.to_string().as_bytes(), "a/b").unwrap();
            assert!(got.bad.is_empty(), "{}", c["name"]);
            assert_eq!(got.offers.len(), c["offers"].as_array().unwrap().len());
        }
    }
}
