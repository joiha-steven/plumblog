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
/// How long the health step waits for the new version, from the canary deployment. Cloudflare
/// routed override requests to the old version for 40-60 s on a real blog Worker (about 4 s on
/// a tiny one, drill 2026-12-07); three minutes leaves room for a slow day.
pub const HEALTH_WINDOW_MS: u64 = 180_000;
/// Consecutive probes that must reach the new version (a valid proof each) before promoting.
pub const HEALTH_PASSES: u32 = 3;
/// A safety net under the window: health checks before giving up whatever the clock says
/// (a clock that never moves, a run without `canary_at`). The admin probes every 3 s.
pub const MAX_HEALTH_TRIES: u32 = 120;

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
    /// [`HEALTH_PASSES`] valid proofs in a row: promote.
    Healthy,
    /// A valid proof, not enough in a row yet: count it, probe again.
    Pass,
    /// No proof (the old version answered, or nothing did): the streak starts over, probe again.
    Retry,
    /// The new version itself answered with a server error: fail `health_failed` and roll back.
    Unhealthy,
    /// The window or the try cap ran out short of [`HEALTH_PASSES`] in a row: roll back, `health_timeout`.
    Timeout,
}

/// One health check, after one browser probe.
#[derive(Clone, Copy, Debug)]
pub struct HealthCheck<'a> {
    /// The stored proof names the new version and this probe's nonce.
    pub proof: bool,
    /// What the browser saw: the probe's HTTP status and [`VERSION_HEADER`] (`None` when it
    /// had no answer or did not say). Trusted only to fail the run, never to promote it.
    pub status: Option<u16>,
    pub seen: Option<&'a str>,
    /// The run's new version id.
    pub new: &'a str,
    /// Valid proofs in a row before this check.
    pub passes: u32,
    /// Milliseconds since the canary deployment.
    pub elapsed_ms: u64,
    /// Checks before this one.
    pub tries: u32,
}

/// The verdict. A server error from the new version fails at once; only [`HEALTH_PASSES`]
/// proofs in a row promote; a proof short of that counts toward the streak and anything else
/// starts it over, until [`HEALTH_WINDOW_MS`] or [`MAX_HEALTH_TRIES`]: any check from then on
/// times out, so a release is promoted only on a full streak inside the window.
#[must_use]
pub fn health(c: &HealthCheck<'_>) -> Health {
    if c.seen == Some(c.new) && c.status.is_some_and(|s| s >= 500) {
        return Health::Unhealthy;
    }
    // Past the window (or the try cap) nothing promotes, not even a check that would complete
    // the streak: the owner was told "3 minutes", and a late streak is not a healthy rollout.
    if c.elapsed_ms >= HEALTH_WINDOW_MS || c.tries + 1 >= MAX_HEALTH_TRIES {
        Health::Timeout
    } else if c.proof && c.passes + 1 >= HEALTH_PASSES {
        Health::Healthy
    } else if c.proof {
        Health::Pass
    } else {
        Health::Retry
    }
}
