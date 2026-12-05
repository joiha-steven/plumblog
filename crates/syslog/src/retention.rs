//! Retention: how much log to keep on the free plan. Run by a daily scheduled job, never per
//! event, so the log costs one write per event plus one bounded batch a day.

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// Keep events younger than `max_age_days`, and at most `max_rows` of them (newest win).
/// One delete takes at most `per_run` rows, oldest first; a run repeats it while the last one
/// was full, up to `passes` times, so a backlog (a burst of events, a lowered cap) of up to
/// `per_run * passes` goes in one day and a bigger one over the following days. D1 counts
/// every deleted row once per table and index (four for `system_log`), so a full day of
/// 6,000 deletes costs about 24,000 of the free plan's 100,000 rows written a day; a normal
/// day deletes about what was logged the day before, in one pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    pub max_age_days: u32,
    pub max_rows: u32,
    pub per_run: u32,
    pub passes: u32,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            max_age_days: 90,
            max_rows: 10_000,
            per_run: 2_000,
            passes: 3,
        }
    }
}

impl Retention {
    /// How many deletes a run that removed `deleted` rows made: it stops after a delete that
    /// was not full, or after `passes`. The caller's subrequest count.
    #[must_use]
    pub fn passes_for(self, deleted: u64) -> u32 {
        passes_for(deleted, self.per_run, self.passes)
    }

    /// Events with `at_ms` below this are past the age limit.
    #[must_use]
    pub fn age_cut_ms(self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(u64::from(self.max_age_days).saturating_mul(DAY_MS))
    }
}

/// How many deletes of at most `per_run` rows a loop that stops after a delete that was not
/// full, or after `max` deletes, made to remove `deleted` rows (at least one).
#[must_use]
pub fn passes_for(deleted: u64, per_run: u32, max: u32) -> u32 {
    let full = deleted / u64::from(per_run.max(1));
    u32::try_from(full.saturating_add(1))
        .unwrap_or(u32::MAX)
        .min(max.max(1))
}

#[cfg(test)]
mod tests {
    use super::{DAY_MS, Retention, passes_for};

    #[test]
    fn passes_count_the_deletes_a_run_made() {
        // Nothing or a partial delete: one pass.
        assert_eq!(passes_for(0, 2_000, 3), 1);
        assert_eq!(passes_for(1_999, 2_000, 3), 1);
        // A full delete, then one that found nothing.
        assert_eq!(passes_for(2_000, 2_000, 3), 2);
        assert_eq!(passes_for(4_100, 2_000, 3), 3);
        // Stopped at the cap with rows left.
        assert_eq!(passes_for(6_000, 2_000, 3), 3);
        assert_eq!(Retention::default().passes_for(6_000), 3);
    }

    #[test]
    fn age_cut_is_overflow_safe() {
        let r = Retention {
            max_age_days: 30,
            ..Retention::default()
        };
        let now = 1_000 * DAY_MS;
        assert_eq!(r.age_cut_ms(now), 970 * DAY_MS);
        assert_eq!(r.age_cut_ms(5), 0);
        let huge = Retention {
            max_age_days: u32::MAX,
            ..r
        };
        assert_eq!(huge.age_cut_ms(now), 0);
        assert_eq!(
            Retention::default(),
            Retention {
                max_age_days: 90,
                max_rows: 10_000,
                per_run: 2_000,
                passes: 3
            }
        );
    }
}
