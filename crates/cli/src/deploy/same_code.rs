//! Cloudflare makes and deploys a new version for every secret put or deleted. It runs the code
//! of the version before it, so the deploy record of that one also says which migrations it
//! expects; without this a rollback to it is refused as unknown. A change `blog` makes is noted
//! at once ([`noting`], `DeployRecord::same_code`); one made in the admin or by the API is
//! proven when a rollback asks ([`code_of`]).

use super::rollback::recent_versions;
use super::{
    ApiError, Call, Client, Code, Endpoint, Failure, Run, Value, active_version, key, malformed,
    str_at,
};
use crate::state::{DeployRecord, SiteState, push_capped};

impl SiteState {
    /// The deploy whose code `version` runs: its own upload, or a secret changed on it since.
    pub(crate) fn deploy_of(&self, version: &str) -> Option<&DeployRecord> {
        self.deploys.iter().rev().find(|d| d.runs(version))
    }
}

/// Cloudflare's refusal to change a secret while the newest upload is not deployed; no version is
/// made. So a version a secret made always runs the code that was live, never an upload's.
const NOT_LIVE: i64 = 10215;

struct Deployment {
    id: String,
    versions: Vec<String>,
}

impl Deployment {
    /// The version, when it alone gets all requests.
    fn only(&self) -> Option<&str> {
        match self.versions.as_slice() {
            [v] => Some(v),
            _ => None,
        }
    }
}

/// What one more deployment list says about a change.
enum After {
    /// The secret had this value already: Cloudflare made no version.
    Nothing,
    Made(String),
    /// Not exactly one deployment more: somebody else's may be among them.
    Unsure,
}

/// What served before the secret changed.
enum Before {
    /// No record knows it, so there is nothing to carry over.
    Unknown,
    Recorded {
        deployment: String,
        version: String,
    },
    Unread(ApiError),
}

/// Runs `change`, which puts or deletes the secret `name` of `worker`, and records the version
/// it makes as the same code as the one before. Recorded only when nothing else was deployed
/// meanwhile; else, and when Cloudflare cannot be read, one line says what that costs. The
/// result is `change`'s own: the secret is changed by then, whatever the record says.
pub(crate) fn noting(
    run: &mut Run,
    worker: &str,
    name: &str,
    change: impl FnOnce(&Client) -> Result<(), ApiError>,
) -> Result<(), Failure> {
    let before = before(run, worker);
    change(run.client).map_err(|e| {
        if e.has_code(NOT_LIVE) {
            secret_not_live(run, name)
        } else {
            run.api(&e)
        }
    })?;
    let why = match before {
        Before::Unknown => return Ok(()),
        Before::Unread(e) => Some(e.message(run.cx.text)),
        Before::Recorded {
            deployment,
            version,
        } => match made_after(run.client, worker, &deployment) {
            Ok(After::Nothing) => return Ok(()),
            Ok(After::Made(new)) => match record(run, &version, &new) {
                Ok(()) => return Ok(()),
                Err(f) => Some(f.message),
            },
            Ok(After::Unsure) => None,
            Err(e) => Some(e.message(run.cx.text)),
        },
    };
    let name = ("name", name.to_string());
    match why {
        Some(why) => run.line(key!("cli.deploy.secret_unread"), &[name, ("reason", why)]),
        None => run.line(key!("cli.deploy.secret_unsure"), &[name]),
    }
    Ok(())
}

fn before(run: &Run, worker: &str) -> Before {
    // A first setup: nothing is recorded, so nothing is asked.
    if run.state.deploys.is_empty() {
        return Before::Unknown;
    }
    let list = match deployments(run.client, worker) {
        Ok(list) => list,
        Err(e) => return Before::Unread(e),
    };
    let live = (list.first()).and_then(|d| Some((d.id.clone(), d.only()?.to_string())));
    match live {
        Some((deployment, version)) if run.state.deploy_of(&version).is_some() => {
            Before::Recorded {
                deployment,
                version,
            }
        }
        _ => Before::Unknown,
    }
}

/// What was deployed since `old`. A new deployment shows at the first read (seen on Cloudflare).
fn made_after(client: &Client, worker: &str, old: &str) -> Result<After, ApiError> {
    let list = deployments(client, worker)?;
    Ok(match list.as_slice() {
        [same, ..] if same.id == old => After::Nothing,
        [new, then, ..] if then.id == old => {
            (new.only()).map_or(After::Unsure, |v| After::Made(v.to_string()))
        }
        _ => After::Unsure,
    })
}

/// Why a secret stays as it is until the next `blog deploy`.
pub(crate) fn secret_not_live(run: &Run, name: &str) -> Failure {
    Failure::new(
        Code::SecretNotLive,
        run.cx.text,
        key!("cli.error.secret_not_live"),
        &[("name", name.to_string())],
    )
}

/// `(newest, live)` when the newest upload is not the version that serves, so that Cloudflare
/// takes no secret.
pub(crate) fn newest_not_live(
    run: &Run,
    worker: &str,
) -> Result<Option<(String, String)>, Failure> {
    let live = active_version(run.client, worker).map_err(|e| run.api(&e))?;
    let all = recent_versions(run.client, worker).map_err(|e| run.api(&e))?;
    let newest = all.into_iter().next().filter(|n| *n != live);
    Ok(newest.map(|n| (n, live)))
}

/// The deploy whose code `target` runs: on record, or proven by Cloudflare. Proven is a version
/// a secret change made, whose first deployment came right after one that served only a version
/// of the same code, and so on back to one on record. A split, another cause or a missing field
/// proves nothing.
pub(super) fn code_of(
    run: &Run,
    worker: &str,
    target: &str,
) -> Result<Option<DeployRecord>, ApiError> {
    if let Some(d) = run.state.deploy_of(target) {
        return Ok(Some(d.clone()));
    }
    let (mut secret_only, Some(etag)) = made_by(run.client, worker, target)? else {
        return Ok(None);
    };
    let list = deployments(run.client, worker)?;
    let mut version = target.to_string();
    while secret_only {
        // Newest first: its first deployment is the last in the list. Each step goes further
        // back, so this ends.
        let first = (list.iter()).rposition(|d| d.versions.contains(&version));
        let Some(before) = first
            .filter(|i| list[*i].only().is_some())
            .and_then(|i| list.get(i + 1)?.only())
        else {
            return Ok(None);
        };
        let (by_secret, Some(same)) = made_by(run.client, worker, before)? else {
            return Ok(None);
        };
        if same != etag {
            return Ok(None);
        }
        if let Some(d) = run.state.deploy_of(before) {
            return Ok(Some(d.clone()));
        }
        secret_only = by_secret;
        version = before.to_string();
    }
    Ok(None)
}

/// Whether a secret change made `version`, and the tag of its code.
fn made_by(
    client: &Client,
    worker: &str,
    version: &str,
) -> Result<(bool, Option<String>), ApiError> {
    let call = Call::new(Endpoint::VersionGet)
        .param("script_name", worker.to_string())
        .param("version_id", version.to_string());
    let v = client.call(&call)?;
    let text = |p: &str| v.pointer(p).and_then(Value::as_str);
    let etag = text("/resources/script/etag").filter(|t| !t.is_empty());
    let by_secret = text("/annotations/workers~1triggered_by") == Some("secret");
    Ok((by_secret, etag.map(str::to_string)))
}

fn record(run: &mut Run, old: &str, new: &str) -> Result<(), Failure> {
    run.update(|s| {
        if let Some(d) = s.deploys.iter_mut().rev().find(|d| d.runs(old)) {
            push_capped(&mut d.same_code, new.to_string());
        }
    })
}

/// Newest first.
fn deployments(client: &Client, worker: &str) -> Result<Vec<Deployment>, ApiError> {
    let bad = || {
        malformed(
            Endpoint::DeploymentList,
            "no deployments[].id and versions[]",
        )
    };
    let r = client
        .call(&Call::new(Endpoint::DeploymentList).param("script_name", worker.to_string()))?;
    let list = r.get("deployments").and_then(Value::as_array);
    list.ok_or_else(bad)?
        .iter()
        .map(|d| {
            let versions = d.get("versions").and_then(Value::as_array);
            let ids = (versions.ok_or_else(bad)?.iter())
                .map(|v| str_at(v, "version_id").map(str::to_string));
            Ok(Deployment {
                id: str_at(d, "id").ok_or_else(bad)?.to_string(),
                versions: ids.collect::<Option<_>>().ok_or_else(bad)?,
            })
        })
        .collect()
}
