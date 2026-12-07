//! The run as stored: `run.json` under `STATE_PREFIX` in the MEDIA bucket. Reading it here;
//! the run steps (with their lease) write it.

use plumblog_release::update::{Run, STATE_PREFIX};
use worker::Bucket;

#[must_use]
pub fn run_key() -> String {
    format!("{STATE_PREFIX}run.json")
}

/// The stored run and its R2 etag (for a conditional write), `None` when there is none.
///
/// # Errors
/// R2 failed, or the object is not a run this build can read (technical text, for the log).
pub async fn load(bucket: &Bucket) -> Result<Option<(Run, String)>, String> {
    let Some(obj) = bucket
        .get(run_key())
        .execute()
        .await
        .map_err(|e| format!("run.json: {e}"))?
    else {
        return Ok(None);
    };
    let etag = obj.etag();
    let text = obj
        .body()
        .ok_or("run.json: no body")?
        .text()
        .await
        .map_err(|e| format!("run.json: {e}"))?;
    let run: Run = serde_json::from_str(&text).map_err(|e| format!("run.json: {e}"))?;
    Ok(Some((run, etag)))
}
