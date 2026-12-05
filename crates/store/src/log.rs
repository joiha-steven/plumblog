//! The owner's timeline (`system_log`).

use plumblog_model::api::IntSetting;
use plumblog_model::{ErrorCode, Result, UserId};
use plumblog_syslog::{Event, EventKind, LogSink, Retention, Scope, Severity};

/// A stored event with its row id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub id: i64,
    pub event: Event,
    /// The actor's display name now; `None` for a system event or a deleted user.
    pub actor_name: Option<String>,
}

/// The kinds whose severity, with no error code, is at least `min`. Derived from
/// [`EventKind::ALL`], so a new kind lands in the right filter by itself.
#[must_use]
pub fn kinds_at_least(min: Severity) -> Vec<EventKind> {
    EventKind::ALL
        .iter()
        .copied()
        .filter(|k| k.base_severity() >= min)
        .collect()
}

/// One page of the timeline, newest first (`at_ms` DESC, id DESC). Every filter set must hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogQuery<'a> {
    pub kind: Option<EventKind>,
    /// Minimum severity of an entry (kind's severity, raised to warning by an error code);
    /// `None` and `Info` filter nothing.
    pub min_severity: Option<Severity>,
    pub error_code: Option<ErrorCode>,
    pub actor: Option<UserId>,
    /// Matches the request id exactly, or the stored detail (subject and fields) containing
    /// this text (plain text: stores escape it like `Event::detail`), ASCII case-insensitive.
    /// Wildcard characters are literal.
    pub text: Option<&'a str>,
    /// Inclusive.
    pub from_ms: Option<u64>,
    /// Exclusive.
    pub to_ms: Option<u64>,
    /// Keyset cursor: `(at_ms, id)` of the last entry of the previous page; the page starts
    /// strictly after it. A pair, not an id alone, because ids need not follow `at_ms`.
    pub before: Option<(u64, i64)>,
    pub limit: u32,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait LogStore {
    /// Returns the row id. `InvalidInput` if the actor does not exist. While anonymity mode
    /// is on, a sign-in kind (`EventKind::is_sign_in`) is not stored and the id is 0.
    async fn append(&self, event: Event) -> Result<i64>;
    /// A stored code this version does not know is `Storage`.
    async fn query_log(&self, query: LogQuery<'_>) -> Result<Vec<LogEntry>>;
    /// Deletes at most `limit` entries, oldest first (`at_ms`, id), among those with
    /// `at_ms < older_than_ms` or outside the newest `keep_max`; returns how many went.
    async fn prune_log(&self, older_than_ms: u64, keep_max: u32, limit: u32) -> Result<u64>;
    /// Claims minute `minute` (ms / 60 000) for `key` (`log_claims`): `true` the first time,
    /// `false` after, writing nothing then (an `INSERT OR IGNORE` on the primary key). Claims
    /// older than the minute before are deleted in the same batch, so the table holds about
    /// one row per key that was refused in the last two minutes.
    async fn claim_log_minute(&self, key: &str, minute: i64) -> Result<bool>;
    /// Counts one write in `rate_counts` (one row per key) unless a limit refuses it, in one
    /// atomic upsert that writes nothing on a refusal:
    /// - the minute: `n` counts writes in `slot.minute` (ms / 60 000) up to `minute_limit`;
    /// - the day: refused when `day_rows` (rows written in `slot.day`, ms / 86 400 000) plus
    ///   `slot.reserve` would pass the cap `day_cap` names; an allowed write adds
    ///   `slot.reserve` to `day_rows` in the same step, so writes counted together cannot all
    ///   pass just under the cap ([`Self::add_day_rows`] then trades it for the real rows).
    ///   [`DayCap::None`] never refuses and reserves nothing.
    ///
    /// A later minute or day restarts its count; an earlier one (a clock behind another
    /// isolate's) counts in the stored one, so it never resets a full count. A limit of 0
    /// refuses every write. A refusal says which limit; when both are full, the minute.
    async fn count_write(&self, slot: &WriteSlot<'_>) -> Result<Counted>;
    /// Adds `rows` to `key`'s `day_rows` while its row is still on `day`; a row on another
    /// day (or none) is left as it is. `rows` is negative when a write wrote less than it
    /// reserved; `day_rows` never goes below 0. One statement.
    async fn add_day_rows(&self, key: &str, day: i64, rows: i64) -> Result<()>;
}

/// One write to count ([`LogStore::count_write`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteSlot<'a> {
    pub key: &'a str,
    pub minute: i64,
    pub minute_limit: u32,
    pub day: i64,
    pub day_cap: DayCap,
    /// Rows a write under a [`DayCap::Setting`] reserves in its day; ignored for
    /// [`DayCap::None`].
    pub reserve: i64,
}

/// The daily row cap of a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayCap {
    /// Not capped (the owner's own session).
    None,
    /// The integer setting's stored value when it is one in range, else its default; read in
    /// the counting statement itself, so the cap costs no query of its own.
    Setting(IntSetting),
}

/// What [`LogStore::count_write`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counted {
    Allowed,
    /// Refused: the minute's count is at its limit.
    Minute,
    /// Refused: the day's rows are at the cap.
    Day,
}

/// The cap a stored setting value gives: digits only and in range, else the default. The
/// memory store's twin of the SQL in the Worker's `count_write`.
#[must_use]
pub fn day_cap_of(setting: &IntSetting, stored: Option<&str>) -> i64 {
    stored
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|n| (setting.min..=setting.max).contains(n))
        .unwrap_or(setting.default)
}

/// Subject of the retention job's own `job.run` event, so the timeline shows when it ran.
pub const RETENTION_JOB: &str = "system_log.retention";

/// The daily retention job (docs/ARCHITECTURE.md, System log): deletes up to
/// `retention.per_run` rows past the age or row cap, again while the last delete was full,
/// at most `retention.passes` times ([`Retention::passes_for`] counts them), then records one `job.run` event with
/// how many went, or the error code if pruning failed. The event is written after the
/// prune, so the log may hold `max_rows + 1` rows until the next run. Recording goes
/// through [`plumblog_syslog::record`]: its failure reaches `report`, never the result.
///
/// # Errors
/// The prune's error.
pub async fn retention_job<S: LogStore + LogSink>(
    store: &S,
    scope: &Scope,
    retention: Retention,
    now_ms: u64,
    report: impl FnOnce(&str),
) -> Result<u64> {
    let mut pruned = Ok(0u64);
    for _ in 0..retention.passes.max(1) {
        let n = match store
            .prune_log(
                retention.age_cut_ms(now_ms),
                retention.max_rows,
                retention.per_run,
            )
            .await
        {
            Ok(n) => n,
            Err(e) => {
                pruned = Err(e);
                break;
            }
        };
        pruned = pruned.map(|total| total + n);
        if n < u64::from(retention.per_run) {
            break;
        }
    }
    let event = scope
        .event(EventKind::ScheduledJob, now_ms)
        .subject(RETENTION_JOB);
    let event = match &pruned {
        Ok(n) => event.field("deleted", &n.to_string()),
        Err(e) => event.error(e.code),
    };
    plumblog_syslog::record(store, event, report).await;
    pruned
}

/// Subject of the expired-sessions job's `job.run` event.
pub const SESSIONS_JOB: &str = "sessions.retention";
/// Most expired sessions one daily run deletes (each counts four rows written: the row, its
/// token index and two others). A sign-in makes one session, so a day rarely expires more;
/// a backlog (the years before this job) drains over the following days.
pub const SESSIONS_PER_RUN: u32 = 1_000;

/// The daily job that deletes expired sessions: they are refused at sign-in already
/// (`find_session` checks the time), so this only keeps the table from growing forever.
/// Deletes up to [`SESSIONS_PER_RUN`] of them, oldest first, then records one `job.run`
/// event with how many went or the error code; recording never changes the result.
///
/// # Errors
/// The delete's error.
pub async fn sessions_job<S: crate::SessionStore + LogSink>(
    store: &S,
    scope: &Scope,
    now_ms: u64,
    report: impl FnOnce(&str),
) -> Result<u64> {
    let now = i64::try_from(now_ms).unwrap_or(i64::MAX);
    let deleted = store.delete_expired_sessions(now, SESSIONS_PER_RUN).await;
    let event = scope
        .event(EventKind::ScheduledJob, now_ms)
        .subject(SESSIONS_JOB);
    let event = match &deleted {
        Ok(n) => event.field("deleted", &n.to_string()),
        Err(e) => event.error(e.code),
    };
    plumblog_syslog::record(store, event, report).await;
    deleted
}
