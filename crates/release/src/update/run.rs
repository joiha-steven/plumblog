//! The update run as data: [`Run`] is kept as JSON in R2 between the browser's requests (one
//! step per request); [`Run::public`] is what the API returns, without the JWTs.

use serde::{Deserialize, Serialize};

/// The steps, in the order they run (the API contract's `StepName`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    VerifySums,
    FetchIndex,
    FetchBlob,
    AssetsSession,
    /// Repeats: one batch of asset files per request.
    UploadAssets,
    Bookmark,
    /// Repeats: one migration file per request.
    Migrate,
    UploadVersion,
    DeployCanary,
    /// Repeats until [`super::HEALTH_PASSES`] proofs in a row, or [`super::HEALTH_WINDOW_MS`].
    Health,
    Promote,
    Cleanup,
}

impl Step {
    pub const ALL: [Self; 12] = [
        Self::VerifySums,
        Self::FetchIndex,
        Self::FetchBlob,
        Self::AssetsSession,
        Self::UploadAssets,
        Self::Bookmark,
        Self::Migrate,
        Self::UploadVersion,
        Self::DeployCanary,
        Self::Health,
        Self::Promote,
        Self::Cleanup,
    ];

    /// 0-based position in [`Self::ALL`].
    #[must_use]
    pub fn position(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    /// The step after this one in [`Self::ALL`]; `None` after `cleanup`. Repeating steps and
    /// skipped ones (no asset to upload, no migration) are the caller's decision.
    #[must_use]
    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self.position() + 1).copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Done,
    Failed,
    RolledBack,
    Cancelled,
}

/// The contract's error codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    TokenMissing,
    TokenRejected,
    AccountMismatch,
    SignatureInvalid,
    HashMismatch,
    OlderRelease,
    MinFrom,
    PackInvalid,
    CloudflareError,
    MigrationFailed,
    HealthFailed,
    /// No probe reached the new version within [`super::HEALTH_WINDOW_MS`]: rolled back.
    HealthTimeout,
    RunBusy,
    RunMissing,
    /// No progress for [`STALL_MS`] between the bookmark and the canary: the owner abandoned
    /// the run ([`Run::can_abandon`]); the bookmark stays.
    Stalled,
}

/// A run with no progress this long may be abandoned. Ten minutes is over three lease
/// lifetimes (the Worker's 180 s lease) plus the browser's retries: a step that is merely slow,
/// or a request that died with its isolate, has had its chances by then.
pub const STALL_MS: u64 = 600_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunError {
    pub code: Code,
    pub step: Step,
    /// Technical, not translated (the admin shows the code's message); never a token.
    pub detail: Option<String>,
}

/// Progress inside a repeating step.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detail {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub files_done: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub files_total: Option<u64>,
    /// The migration file the step runs (or ran last).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub migration: Option<String>,
}

/// One update, as stored. Fields after `previous_version_id` are the Worker's own and never
/// leave it ([`Run::public`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    /// `X.Y.Z` being installed.
    pub version: String,
    /// `X.Y.Z` running when the run started.
    pub from_version: String,
    /// The step the next `next` request runs (or the one that failed).
    pub step: Step,
    pub status: Status,
    #[serde(default)]
    pub detail: Detail,
    pub error: Option<RunError>,
    /// D1 Time Travel bookmark taken before the first migration.
    pub bookmark: Option<String>,
    /// The version serving 100% when the run started: what rollback deploys.
    pub previous_version_id: String,
    /// `SHA256SUMS` text whose signature (file and trusted comment) was verified.
    #[serde(default)]
    pub sums: Option<String>,
    /// Its verified trusted comment (carries `version:X.Y.Z`).
    #[serde(default)]
    pub trusted_comment: Option<String>,
    /// SHA-256 of the index JSON, as listed in `sums`.
    #[serde(default)]
    pub index_sha256: Option<String>,
    /// The assets upload session JWT (secret).
    #[serde(default)]
    pub assets_jwt: Option<String>,
    /// Hashes Cloudflare still waits for, per bucket ([`super::plan_batch`]).
    #[serde(default)]
    pub buckets: Vec<Vec<String>>,
    /// The JWT the version upload sends as `assets.jwt` (secret, single use).
    #[serde(default)]
    pub completion_jwt: Option<String>,
    #[serde(default)]
    pub new_version_id: Option<String>,
    /// Migrations this run applied, in order.
    #[serde(default)]
    pub migrations_applied: Vec<String>,
    #[serde(default)]
    pub health_tries: u32,
    /// Valid proofs in a row at `health`.
    #[serde(default)]
    pub health_passes: u32,
    /// When `deploy_canary` deployed (ms): the health window counts from here.
    #[serde(default)]
    pub canary_at: Option<u64>,
    /// When `start` stored the run (ms).
    #[serde(default)]
    pub started_at: Option<u64>,
    /// When a step last ran (ms); a refused request does not count. [`Run::can_abandon`] reads it.
    #[serde(default)]
    pub moved_at: Option<u64>,
}

/// What `GET /api/v1/update` and `POST /api/v1/update/run` return: the contract's `Run`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunView<'a> {
    pub id: &'a str,
    pub version: &'a str,
    pub from_version: &'a str,
    pub step: Step,
    /// [`Step::position`].
    pub index: usize,
    /// Number of step kinds ([`Step::ALL`]).
    pub total: usize,
    pub status: Status,
    pub detail: &'a Detail,
    pub error: Option<&'a RunError>,
    pub bookmark: Option<&'a str>,
    pub previous_version_id: &'a str,
}

impl Run {
    /// A run at its first step.
    #[must_use]
    pub fn new(id: String, version: String, from_version: String, previous: String) -> Self {
        Self {
            id,
            version,
            from_version,
            step: Step::VerifySums,
            status: Status::Running,
            detail: Detail::default(),
            error: None,
            bookmark: None,
            previous_version_id: previous,
            sums: None,
            trusted_comment: None,
            index_sha256: None,
            assets_jwt: None,
            buckets: Vec::new(),
            completion_jwt: None,
            new_version_id: None,
            migrations_applied: Vec::new(),
            health_tries: 0,
            health_passes: 0,
            canary_at: None,
            started_at: None,
            moved_at: None,
        }
    }

    #[must_use]
    pub fn public(&self) -> RunView<'_> {
        RunView {
            id: &self.id,
            version: &self.version,
            from_version: &self.from_version,
            step: self.step,
            index: self.step.position(),
            total: Step::ALL.len(),
            status: self.status,
            detail: &self.detail,
            error: self.error.as_ref(),
            bookmark: self.bookmark.as_deref(),
            previous_version_id: &self.previous_version_id,
        }
    }

    /// Marks the run failed at its current step.
    pub fn fail(&mut self, code: Code, detail: Option<String>) {
        self.status = Status::Failed;
        self.error = Some(RunError {
            code,
            step: self.step,
            detail,
        });
    }

    /// A `start` must answer `run_busy` while this run is still going.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.status == Status::Running
    }

    /// The new version may be deployed (at 0% or more): a stop must redeploy the previous
    /// version, so `cancel` is refused and `rollback` deploys it.
    #[must_use]
    pub fn deployed(&self) -> bool {
        self.step >= Step::DeployCanary && self.new_version_id.is_some()
    }

    /// `cancel` is allowed: running and nothing deployed. Migrations may have run: the
    /// bookmark (if any) is still offered.
    #[must_use]
    pub fn cancellable(&self) -> bool {
        self.busy() && !self.deployed()
    }

    /// `rollback` is allowed: the run failed (a failure before the canary has nothing to
    /// redeploy, only the bookmark to offer).
    #[must_use]
    pub fn can_roll_back(&self) -> bool {
        self.status == Status::Failed
    }

    /// `abandon` is allowed: running, a bookmark taken (cancel is refused), before
    /// `deploy_canary` (no canary to roll back), no live lease (`lease_until`, ms) and no
    /// progress for over [`STALL_MS`] (from `moved_at`, else `started_at`). Without it a run
    /// that Cloudflare keeps refusing there could only be continued, forever.
    #[must_use]
    pub fn can_abandon(&self, now: u64, lease_until: Option<u64>) -> bool {
        let since = self.moved_at.or(self.started_at).unwrap_or(0);
        self.busy()
            && self.bookmark.is_some()
            && self.step < Step::DeployCanary
            && lease_until.is_none_or(|t| t <= now)
            && now.saturating_sub(since) > STALL_MS
    }
}
