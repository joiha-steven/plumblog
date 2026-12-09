//! The site time zone: an IANA name and its current rule (a POSIX TZ string such as
//! `CET-1CEST,M3.5.0,M10.5.0/3`), from the generated table in `zone/table.rs` (see
//! `tests/zone_table.rs`). Pure arithmetic, no I/O and no zone database in the wasm: only
//! today's rule of each zone is known, so a date before a zone's last rule change may be an
//! hour off near midnight (docs/decisions/2026-12-05-site-time-zone.md).
//!
//! Instants stay UTC everywhere (storage, feeds, sitemap, JSON-LD); a zone only decides which
//! calendar day an instant falls on, for the admin and, unless a later anonymity mode says
//! otherwise, for the reader's date display and the archive's year boundaries.

mod rule;
mod table;

use rule::Rule;

/// A time zone from the table. `Copy`: two string pointers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zone {
    name: &'static str,
    rule: &'static str,
}

/// The setting's key.
pub const SETTING: &str = "site_timezone";

impl Zone {
    pub const UTC: Zone = Zone {
        name: "UTC",
        rule: "UTC0",
    };

    /// The zone called `name`: its canonical name, or an alias of one (`Asia/Saigon` is
    /// `Asia/Ho_Chi_Minh`), in any letter case. `None` for a name the table does not know.
    #[must_use]
    pub fn parse(name: &str) -> Option<Zone> {
        let found = |n: &str| {
            table::ZONES
                .binary_search_by(|(z, _)| z.cmp(&n))
                .ok()
                .map(|i| table::ZONES[i])
        };
        let exact = found(name).or_else(|| {
            table::ALIASES
                .binary_search_by(|(a, _)| a.cmp(&name))
                .ok()
                .and_then(|i| found(table::ALIASES[i].1))
        });
        let (name, rule) = exact.or_else(|| {
            // Letter case is ignored, as the IANA names themselves do.
            table::ZONES
                .iter()
                .copied()
                .find(|(z, _)| z.eq_ignore_ascii_case(name))
                .or_else(|| {
                    table::ALIASES
                        .iter()
                        .find(|(a, _)| a.eq_ignore_ascii_case(name))
                        .and_then(|(_, to)| found(to))
                })
        })?;
        Some(Zone {
            name,
            rule: table::RULES[usize::from(rule)],
        })
    }

    /// Old names a browser may still report for its own zone (`Asia/Saigon`, from ICU's
    /// legacy ids), each with its canonical zone: the aliases shaped like a zone ("Area/City").
    /// Links such as `US/Eastern` or `Japan` are left out, since browsers report those by the
    /// canonical name. The admin gets them generated (`zone-aliases.gen.ts`) to name the
    /// device's zone before its first paint, with no request.
    pub fn browser_aliases() -> impl Iterator<Item = (&'static str, &'static str)> {
        const AREAS: [&str; 10] = [
            "Africa",
            "America",
            "Antarctica",
            "Arctic",
            "Asia",
            "Atlantic",
            "Australia",
            "Europe",
            "Indian",
            "Pacific",
        ];
        table::ALIASES.iter().copied().filter(|(a, _)| {
            a.split_once('/')
                .is_some_and(|(area, _)| AREAS.contains(&area))
        })
    }

    /// The canonical IANA name.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.name
    }

    fn rule(self) -> Rule {
        // The table is generated from rules this parser accepts (a test checks every one).
        Rule::parse(self.rule).unwrap_or(Rule::UTC)
    }

    /// Seconds east of UTC at the instant `unix` (seconds).
    #[must_use]
    pub fn offset_at(self, unix: i64) -> i32 {
        self.rule().offset_at(unix)
    }

    /// The instant of a wall-clock time in this zone, given as seconds since 1970-01-01
    /// 00:00:00 read as if it were UTC. A time that does not exist (the hour skipped when
    /// clocks go forward) moves forward by the gap; a time that happens twice (clocks go
    /// back) is the earlier one.
    #[must_use]
    pub fn local_to_unix(self, local: i64) -> i64 {
        let rule = self.rule();
        let before = rule.offset_at(local - 86_400);
        let after = rule.offset_at(local + 86_400);
        let a = local - i64::from(before);
        let b = local - i64::from(after);
        // Both fit: the time happens twice. Neither: it is skipped, so go on from the earlier clock.
        match (rule.offset_at(a) == before, rule.offset_at(b) == after) {
            (true, true) => a.min(b),
            (false, true) => b,
            _ => a,
        }
    }

    /// The calendar day (year, month, day) the instant `unix` falls on in this zone.
    #[must_use]
    pub fn civil(self, unix: i64) -> (i32, u32, u32) {
        civil_utc(unix + i64::from(self.offset_at(unix)))
    }

    /// The instant the calendar `year` starts in this zone (local January 1, 00:00).
    #[must_use]
    pub fn year_start(self, year: i32) -> i64 {
        self.local_to_unix(rule::days_from_civil(i64::from(year), 1, 1) * 86_400)
    }

    /// The offset in force when a year starts under today's rule (the same every year): the one
    /// that turns an instant into its local year when many years are grouped at once, right
    /// except within hours of New Year under an older rule of the zone.
    #[must_use]
    pub fn year_offset(self) -> i32 {
        self.offset_at(self.year_start(2026))
    }
}

/// Every canonical zone name, sorted. The one list the admin offers.
pub fn names() -> impl Iterator<Item = &'static str> {
    table::ZONES.iter().map(|(n, _)| *n)
}

/// The version of the tz database the table was generated from.
pub const TZ_VERSION: &str = table::TZ_VERSION;

/// Calendar date of `secs` since the epoch, read as UTC (Hinnant's days-to-civil).
#[must_use]
pub fn civil_utc(secs: i64) -> (i32, u32, u32) {
    let (y, m, d) = rule::civil_from_days(secs.div_euclid(86_400));
    (
        i32::try_from(y).unwrap_or(i32::MAX),
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

/// How far from New Year (UTC) a moment must be for [`settled_year`] to name its year.
pub const SETTLED_MARGIN_SECS: i64 = 60 * 3600;

/// The year every reader on Earth is in at `secs` and for [`SETTLED_MARGIN_SECS`] on either
/// side; `None` within that margin of a New Year (UTC). Readers' zones span UTC-12 to UTC+14,
/// so a date shown without its year is never read in another year: the daily run (03:10 UTC,
/// which stores this as [`crate::api::THIS_YEAR_SETTING`]) clears it on Dec 30, and a missed
/// run still leaves the Dec 31 one before the first reader's New Year (10:00 UTC, UTC+14).
#[must_use]
pub fn settled_year(secs: i64) -> Option<i32> {
    let before = civil_utc(secs.saturating_sub(SETTLED_MARGIN_SECS)).0;
    (before == civil_utc(secs.saturating_add(SETTLED_MARGIN_SECS)).0).then_some(before)
}

/// The first second (since the epoch) at which `year` is no longer [`settled_year`]: the next
/// New Year (UTC) less [`SETTLED_MARGIN_SECS`], Dec 29 12:00 UTC. A stored year is stale from
/// then on whatever wrote it, so a site whose daily run stopped can tell without the run.
#[must_use]
pub fn settled_until(year: i32) -> i64 {
    rule::days_from_civil(i64::from(year) + 1, 1, 1) * 86_400 - SETTLED_MARGIN_SECS
}

/// `stored` while it is still the settled year at `secs`, else `None`: the page builder's
/// guard, so a stale year is never used even when clearing it failed.
#[must_use]
pub fn live_year(stored: Option<i32>, secs: i64) -> Option<i32> {
    stored.filter(|y| secs < settled_until(*y))
}

#[cfg(test)]
mod tests;
