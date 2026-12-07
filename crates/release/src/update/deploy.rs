//! Deployment bodies and the health check. The new version first goes out at 0% next to the
//! old one at 100%; only requests carrying the override header reach it, so a broken release
//! is never public (decision 2026-12-07-self-update-drill).

use serde_json::{Value, json};

/// The header the Worker sends with its running version's id (crates/worker, `/healthz`).
pub const VERSION_HEADER: &str = "x-plumblog-version";
/// Routes one request to a deployed version, whatever its percentage.
/// <https://developers.cloudflare.com/workers/configuration/versions-and-deployments/gradual-deployments/#version-overrides>
pub const OVERRIDE_HEADER: &str = "Cloudflare-Workers-Version-Overrides";
/// What the health step requests.
pub const HEALTH_PATH: &str = "/healthz";
/// Health requests before `health_failed`. The drill saw the first 1-2 probes after a
/// deployment still reach the old version; one probe per request, so this is about as many
/// browser round trips.
pub const MAX_HEALTH_TRIES: u32 = 10;

fn deployment(versions: &[(&str, u32)]) -> Value {
    let v: Vec<Value> = versions
        .iter()
        .map(|(id, p)| json!({"version_id": id, "percentage": p}))
        .collect();
    json!({"strategy": "percentage", "versions": v})
}

/// `POST .../deployments`: old at 100%, new at 0%.
#[must_use]
pub fn canary_body(old: &str, new: &str) -> Value {
    deployment(&[(old, 100), (new, 0)])
}

/// The new version alone at 100%.
#[must_use]
pub fn promote_body(new: &str) -> Value {
    deployment(&[(new, 100)])
}

/// The version that served before the run, alone at 100%.
#[must_use]
pub fn rollback_body(old: &str) -> Value {
    deployment(&[(old, 100)])
}

/// [`OVERRIDE_HEADER`]'s value: `<script>="<version>"`.
#[must_use]
pub fn override_value(script: &str, version: &str) -> String {
    format!("{script}=\"{version}\"")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// The new version answered: promote.
    Healthy,
    /// Not yet (old version, error, no answer): count the try, ask again.
    Retry,
    /// [`MAX_HEALTH_TRIES`] reached: fail with `health_failed`.
    Failed,
}

/// One probe's verdict. `status` and `seen` are the response's status and
/// [`VERSION_HEADER`] (`None` for both when the request failed); `tries` counts probes before
/// this one. Healthy only on a 2xx from the new version itself.
#[must_use]
pub fn health(status: Option<u16>, seen: Option<&str>, new: &str, tries: u32) -> Health {
    let ok = matches!(status, Some(s) if (200..300).contains(&s));
    if ok && seen == Some(new) {
        Health::Healthy
    } else if tries + 1 >= MAX_HEALTH_TRIES {
        Health::Failed
    } else {
        Health::Retry
    }
}
