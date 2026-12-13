//! Stand-in for the jobs Worker deploy (part A of decision 2026-12-13-plugin-worker, coming as
//! `plugin_deploy.rs`): the same calls, deploying nothing. Test builds can make it fail.

use plumblog_model::{Error, ErrorCode};
use worker::Env;

pub(super) type JobsError = Error;

/// A plugin's background part that was deployed.
pub(super) struct Part {
    pub(super) name: String,
    pub(super) version: String,
}

/// One left out, and why.
pub(super) struct Skipped {
    pub(super) name: String,
    pub(super) reason: String,
}

pub(super) struct JobsDeployed {
    pub(super) parts: Vec<Part>,
    pub(super) skipped: Vec<Skipped>,
    pub(super) created: bool,
}

/// What a deploy would meet.
#[allow(dead_code)] // The real call answers all three.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Readiness {
    Ready,
    NeedsToken,
    NoJobsYet,
}

/// Rebuilds the jobs Worker from the switched-on parts, with `token` or the remembered one.
pub(super) async fn deploy_jobs(
    env: &Env,
    token: Option<&str>,
) -> std::result::Result<JobsDeployed, JobsError> {
    let _ = token;
    crate::test_hooks::fail_env(env, "plugin:deploy_jobs", ErrorCode::UpdateCloudflareError)
        .await?;
    Ok(JobsDeployed {
        parts: Vec::new(),
        skipped: Vec::new(),
        created: false,
    })
}

pub(super) async fn can_deploy(env: &Env) -> Readiness {
    let _ = env;
    std::future::ready(Readiness::Ready).await
}
