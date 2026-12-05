//! Anonymity mode in storage (docs/decisions/2026-12-05-anonymity-mode.md). Every rule is
//! gated on the stored setting inside the write itself ([`ON_SQL`]), so no caller can forget
//! it and no rule costs a read: the log insert of a sign-in kind, migration 0027's triggers
//! (revoked tokens, used invites, passkey names and times) and [`AnonymityStore::anonymity_sweep`].

use plumblog_model::Result;
use plumblog_model::api::{ANONYMITY_LOG_DAYS, ANONYMITY_SETTING};
use plumblog_model::zone;

/// SQL that is true while the mode is on: the one settings row, read by its primary key.
/// The API stores the value re-serialised, so `true` is exactly the text `true`.
pub const ON_SQL: &str =
    "EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')";

/// Rows of the system log one sweep pass deletes at most (as retention's `per_run`).
pub const SWEEP_PER_RUN: u32 = 2_000;
/// Passes of one sweep at most, each one batch (as retention's `passes`).
pub const SWEEP_PASSES: u32 = 3;
/// Subject of the sweep's `job.run` event in the daily run.
pub const SWEEP_JOB: &str = "anonymity.sweep";

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// Whether `value_json` of [`ANONYMITY_SETTING`] means on. Anything but `true` is off, so a
/// bad row never switches the site.
#[must_use]
pub fn is_on(value_json: Option<&str>) -> bool {
    value_json == Some("true")
}

/// [`is_on`] over every setting, as the reader loads them.
#[must_use]
pub fn on_in(settings: &[(String, String)]) -> bool {
    is_on(
        settings
            .iter()
            .find(|(k, _)| k == ANONYMITY_SETTING)
            .map(|(_, v)| v.as_str()),
    )
}

/// System log entries at or before this are past the mode's retention.
#[must_use]
pub fn log_cut_ms(now_ms: u64) -> u64 {
    now_ms.saturating_sub(u64::from(ANONYMITY_LOG_DAYS) * DAY_MS)
}

/// What one sweep pass removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// System log rows: sign-in kinds and rows older than [`ANONYMITY_LOG_DAYS`].
    pub log: u64,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait AnonymityStore {
    /// One pass, one batch, every statement gated on the mode: deletes `site_timezone`
    /// (bumping the content version when it existed), revoked tokens and used invites, clears
    /// every passkey's name and last-used time, and deletes up to `limit` system log rows that
    /// are a sign-in kind or older than [`log_cut_ms`], oldest first. While the mode is off it
    /// changes nothing.
    async fn anonymity_sweep(&self, now_ms: u64, limit: u32) -> Result<Swept>;
}

/// The setting the sweep deletes.
pub const ZONE_SETTING: &str = zone::SETTING;

/// Runs [`AnonymityStore::anonymity_sweep`] while the last pass was full, at most
/// [`SWEEP_PASSES`] times; returns the log rows deleted.
///
/// # Errors
/// The first failing pass's error.
pub async fn sweep<S: AnonymityStore>(store: &S, now_ms: u64) -> Result<u64> {
    let mut total = 0u64;
    for _ in 0..SWEEP_PASSES {
        let n = store.anonymity_sweep(now_ms, SWEEP_PER_RUN).await?.log;
        total = total.saturating_add(n);
        if n < u64::from(SWEEP_PER_RUN) {
            break;
        }
    }
    Ok(total)
}

/// Passes a sweep that deleted `deleted` rows made (the caller's subrequest count).
#[must_use]
pub fn passes_for(deleted: u64) -> u32 {
    plumblog_syslog::passes_for(deleted, SWEEP_PER_RUN, SWEEP_PASSES)
}

#[cfg(test)]
mod tests {
    use super::{DAY_MS, is_on, log_cut_ms, on_in};

    #[test]
    fn only_true_is_on() {
        assert!(is_on(Some("true")));
        for v in [
            None,
            Some("false"),
            Some("\"true\""),
            Some("1"),
            Some("TRUE"),
        ] {
            assert!(!is_on(v), "{v:?}");
        }
        let s = |v: &str| vec![("anonymity".to_owned(), v.to_owned())];
        assert!(on_in(&s("true")));
        assert!(!on_in(&s("false")));
        assert!(!on_in(&[]));
    }

    #[test]
    fn log_cut_is_seven_days_and_saturates() {
        assert_eq!(log_cut_ms(10 * DAY_MS), 3 * DAY_MS);
        assert_eq!(log_cut_ms(1), 0);
    }
}
