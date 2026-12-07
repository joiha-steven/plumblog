//! `GET /api/v1/update`: what runs, what GitHub offers, and whether it may be installed here
//! (the contract in decision 2026-12-07-admin-update). The release is checked in full on every
//! call (signature, `SHA256SUMS`, index), from the cached copy: a few ms of CPU.

use plumblog_model::plan::Plan;
use plumblog_release::Version;
use plumblog_release::update::{Blocked, Code, FREE_BATCH_FILES, Refusal};
use serde_json::{Value, json};

use super::cloudflare::{self, TOKEN_SECRET};
use super::config::{self, RELEASE_PAGE};
use super::github::{self, Release};
use super::state;
use super::verify::{self, Verdict};
use crate::api::Ctx;

/// `blocked` for a site whose Worker lacks `CF_ACCOUNT_ID`/`CF_SCRIPT_NAME`: run `blog deploy`
/// once (not a gate refusal, so not in [`Blocked`]).
pub const NEEDS_DEPLOY: &str = "needs_deploy";

/// A Worker variable, `None` when unset or empty.
pub fn var(env: &worker::Env, name: &str) -> Option<String> {
    env.var(name)
        .ok()
        .map(|v| v.to_string())
        .filter(|s| !s.trim().is_empty())
}

/// Whether the owner stored a token as the Worker secret.
#[must_use]
pub fn token_remembered(env: &worker::Env) -> bool {
    env.secret(TOKEN_SECRET)
        .is_ok_and(|s| !s.to_string().trim().is_empty())
}

/// The status object. Never fails: what cannot be learnt is `null`, `github_unreachable`, or
/// an `error` code, and the reason is logged.
pub async fn status(ctx: &Ctx, refresh: bool) -> String {
    let log = format!("[{}]", ctx.request_id.as_str());
    let env = &ctx.env;
    let bases = config::bases(|n| var(env, n));
    let running = Version::current();
    let mut out = json!({
        "running": {"version": running.to_string(), "version_id": crate::version_id(env)},
        "latest": null,
        "available": false,
        "blocked": null,
        "error": null,
        "min_from": null,
        "remember_token": token_remembered(env),
        "batch_files": if ctx.plan().await == Plan::Free { json!(FREE_BATCH_FILES) } else { Value::Null },
        "run": null,
    });
    let Ok(bucket) = env.bucket("MEDIA") else {
        worker::console_error!("{log} update: no MEDIA binding");
        out["blocked"] = json!(Blocked::GithubUnreachable);
        return out.to_string();
    };
    match state::load(&bucket).await {
        Ok(Some((run, _))) => out["run"] = json!(run.public()),
        Ok(None) => {}
        Err(e) => worker::console_error!("{log} update: {e}"),
    }
    let release = match github::latest(&bucket, &bases, ctx.now, refresh, &log).await {
        Ok(Some(r)) => r,
        Ok(None) => return out.to_string(),
        Err(github::Unreachable(why)) => {
            worker::console_error!("{log} update: GitHub unreachable: {why}");
            out["blocked"] = json!(Blocked::GithubUnreachable);
            return out.to_string();
        }
    };
    out["latest"] = json!({
        "version": release.version.to_string(),
        "published_at": release.published_at,
        "url": format!("{RELEASE_PAGE}{}", release.version.tag()),
        "notes_html": plumblog_markdown::render(&release.body, plumblog_markdown::Options::default()).html,
    });
    match check(ctx, running, &release).await {
        Ok(min_from) => {
            out["available"] = json!(true);
            out["min_from"] = json!(min_from);
            if cloudflare::site(env).is_none() {
                out["blocked"] = json!(NEEDS_DEPLOY);
            }
        }
        Err(Verdict::Refused(r)) if r.blocked().is_some() => {
            out["blocked"] = json!(r.blocked());
            if let Refusal::MinFrom(v) = &r {
                out["min_from"] = json!(v);
            }
        }
        Err(v) => {
            worker::console_error!(
                "{log} update: release {} refused: {:?}: {}",
                release.version,
                v.code(),
                v.detail()
            );
            out["error"] = json!(v.code());
        }
    }
    out.to_string()
}

/// The release checked as far as the files allow; the index's `min_from` when installable.
async fn check(ctx: &Ctx, running: Version, rel: &Release) -> Result<String, Verdict> {
    let (Some(sums), Some(minisig)) = (&rel.sums, &rel.minisig) else {
        // No signed list: an old release, or not one of ours. Versions still decide first.
        return Err(Verdict::Refused(match rel.version.cmp(&running) {
            std::cmp::Ordering::Less => Refusal::Older,
            std::cmp::Ordering::Equal => Refusal::Same,
            std::cmp::Ordering::Greater => Refusal::NoPack,
        }));
    };
    let key = config::release_key(|n| var(&ctx.env, n))
        .map_err(|e| Verdict::Invalid(Code::SignatureInvalid, format!("release key: {e:?}")))?;
    let index = verify::release(
        &ctx.crypto,
        &key,
        running,
        rel.version,
        sums,
        minisig,
        rel.index.as_deref(),
    )
    .await?;
    // `SHA256SUMS` lists a pack whose index GitHub does not have.
    index
        .map(|i| i.min_from)
        .ok_or(Verdict::Refused(Refusal::NoPack))
}
