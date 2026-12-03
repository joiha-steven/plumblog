//! The fixed SQL sent to the Analytics Engine SQL API (docs/ARCHITECTURE.md, Analytics). Only
//! the functions and clauses its docs list (count, count(DISTINCT), sum, min, max, countIf,
//! sumIf, if, quantileExactWeighted, argMax, toStartOfInterval, toDateTime, now, INTERVAL,
//! GROUP BY, HAVING, ORDER BY, LIMIT): the worker-test fake refuses anything else. Values put
//! into the text are only the dataset name ([`Dataset`]), days we format ([`Day`]) and paths
//! from D1 ([`quote`]); never a caller's text. Point layout: crates/worker/js/stats.mjs.

use std::fmt::{self, Write as _};

/// A UTC day, as days since 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(pub i64);

const DAY_MS: i64 = 86_400_000;

impl Day {
    /// The UTC day holding `ms` (unix milliseconds).
    #[must_use]
    pub fn from_ms(ms: i64) -> Self {
        Self(ms.div_euclid(DAY_MS))
    }

    #[must_use]
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }

    #[must_use]
    pub fn minus(self, n: i64) -> Self {
        Self(self.0 - n)
    }

    /// `YYYY-MM-DD` (as stored in `stats_daily.day`), or the start of a date-time
    /// (`YYYY-MM-DD hh:mm:ss` as `ClickHouse` writes one, or ISO `...T...`); `None` otherwise.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let s = text;
        let bytes = s.as_bytes();
        if bytes.len() < 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || (bytes.len() > 10 && bytes[10] != b' ' && bytes[10] != b'T')
        {
            return None;
        }
        let num = |r: std::ops::Range<usize>| -> Option<i64> {
            let t = s.get(r)?;
            t.bytes()
                .all(|c| c.is_ascii_digit())
                .then(|| t.parse().ok())?
        };
        let (year, month, mday) = (num(0..4)?, num(5..7)?, num(8..10)?);
        if !(1..=12).contains(&month) || !(1..=31).contains(&mday) {
            return None;
        }
        let day = Self(days_from_civil(year, month, mday));
        (day.to_string() == s[..10]).then_some(day)
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (y, m, d) = civil_from_days(self.0);
        write!(f, "{y:04}-{m:02}-{d:02}")
    }
}

/// H. Hinnant's `days_from_civil`: no date crate in the wasm.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// H. Hinnant's `civil_from_days`.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The site's dataset name, checked to be a plain SQL identifier, so it goes into the text
/// unquoted (`plumblog_model::stats_dataset`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dataset(String);

impl Dataset {
    /// From the Worker's `PLUMBLOG_SITE_ID` marker; `None` unless `[a-z0-9_]`, 1..=64 bytes.
    #[must_use]
    pub fn from_marker(marker: &str) -> Option<Self> {
        let ok = !marker.is_empty()
            && marker.len() <= 64
            && marker
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
        ok.then(|| Self(plumblog_model::stats_dataset(marker)))
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.0
    }
}

/// `s` as an SQL string literal (`'` and `\` doubled); `None` if it holds a control character
/// or is over 1,024 bytes. Only for paths read from D1.
#[must_use]
pub fn quote(s: &str) -> Option<String> {
    if s.len() > 1024 || s.chars().any(char::is_control) {
        return None;
    }
    Some(format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''")))
}

/// How many paths of one post a per-post query lists.
pub const POST_PATHS: usize = 20;

/// Visitors in the last 5 minutes (view and depth points), and the largest sample interval.
#[must_use]
pub fn live(ds: &Dataset) -> String {
    format!(
        "SELECT count(DISTINCT index1) AS visitors, max(_sample_interval) AS sample FROM {ds} \
         WHERE timestamp > now() - INTERVAL '5' MINUTE AND {READS} FORMAT JSON",
        ds = ds.name(),
    )
}

/// Top keys of the dimension `kind` (one of [`DIMS`]) over the view points of the days
/// `from..=to` that read one of `paths` (each already [`quote`]d; at most [`POST_PATHS`]).
/// `None` when `kind` is no dimension or there is no path.
#[must_use]
pub fn post_breakdown(
    ds: &Dataset,
    from: Day,
    to: Day,
    kind: &str,
    paths: &[String],
) -> Option<String> {
    let dim = DIMS.iter().find(|d| d.kind == kind)?;
    if paths.is_empty() || paths.len() > POST_PATHS {
        return None;
    }
    let any = paths
        .iter()
        .map(|p| format!("blob2 = {p}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    Some(format!(
        "SELECT {b} AS k, sum(_sample_interval) AS views, count(DISTINCT index1) AS visitors FROM {ds} \
         WHERE {r} AND blob1 = 'view' AND ({any}) AND {b} != '' GROUP BY k \
         ORDER BY views DESC, k LIMIT {cap} FORMAT JSON",
        b = dim.blob,
        ds = ds.name(),
        r = range(from, to.next()),
        cap = dim.cap,
    ))
}

/// `timestamp` within `[from, to)`.
fn range(from: Day, to: Day) -> String {
    format!(
        "timestamp >= toDateTime('{from} 00:00:00') AND timestamp < toDateTime('{to} 00:00:00')"
    )
}

/// One day's points.
fn on(day: Day) -> String {
    range(day, day.next())
}

/// Views and depth points (a feed fetch is no reader).
const READS: &str = "(blob1 = 'view' OR blob1 = 'depth')";

/// Visitors over view and depth points: exact for a finished day; for today, the sum of each
/// view's "first view today" flag (double1 site-wide, double2 per post), which a day's
/// distinct count cannot give before the day ends without reading every index.
fn visitors(final_day: bool, per_post: bool) -> &'static str {
    match (final_day, per_post) {
        (true, _) => "count(DISTINCT index1)",
        (false, false) => "sum(double1 * _sample_interval)",
        (false, true) => "sum(double2 * _sample_interval)",
    }
}

/// Read-through columns over view and depth points. A depth point is one hide, incremental
/// (`double3` the depth before, `double4` the new deepest), so a view's first hide has
/// `double3 = 0` and each threshold is crossed by exactly one hide. The engaged median is
/// per hide with engaged time (weight 0 drops the others), an approximation of per view.
const DEPTH: &str = "sumIf(_sample_interval, blob1 = 'depth' AND double3 = 0) AS depth_views, \
sumIf(_sample_interval, blob1 = 'depth' AND double3 < 25 AND double4 >= 25) AS reached_25, \
sumIf(_sample_interval, blob1 = 'depth' AND double3 < 50 AND double4 >= 50) AS reached_50, \
sumIf(_sample_interval, blob1 = 'depth' AND double3 < 75 AND double4 >= 75) AS reached_75, \
sumIf(_sample_interval, blob1 = 'depth' AND double3 < 100 AND double4 >= 100) AS reached_100, \
sumIf(_sample_interval, blob1 = 'depth' AND double5 > 0) AS engaged_n, \
quantileExactWeighted(0.5)(double5, if(blob1 = 'depth' AND double5 > 0, _sample_interval, 0)) AS engaged_ms";

/// A breakdown of view points by one blob. `cap` is how many keys a day keeps; the rest are
/// one `(other)` row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dim {
    pub kind: &'static str,
    pub blob: &'static str,
    pub cap: u32,
}

/// The view-point breakdowns, in row order. Caps: see `rows::MAX_SITE_ROWS`.
pub const DIMS: [Dim; 10] = [
    Dim {
        kind: "channel",
        blob: "blob4",
        cap: 8,
    },
    Dim {
        kind: "ref",
        blob: "blob5",
        cap: 15,
    },
    Dim {
        kind: "utm_source",
        blob: "blob6",
        cap: 8,
    },
    Dim {
        kind: "utm_medium",
        blob: "blob7",
        cap: 8,
    },
    Dim {
        kind: "utm_campaign",
        blob: "blob8",
        cap: 8,
    },
    Dim {
        kind: "country",
        blob: "blob9",
        cap: 15,
    },
    Dim {
        kind: "device",
        blob: "blob10",
        cap: 4,
    },
    Dim {
        kind: "os",
        blob: "blob11",
        cap: 6,
    },
    Dim {
        kind: "browser",
        blob: "blob12",
        cap: 6,
    },
    Dim {
        kind: "lang",
        blob: "blob3",
        cap: 6,
    },
];
/// On-site search terms (blob13), and those with no results (double6): shown only when
/// searched at least twice that day.
pub const SEARCH: Dim = Dim {
    kind: "search",
    blob: "blob13",
    cap: 8,
};
pub const SEARCH_ZERO: Dim = Dim {
    kind: "search_zero",
    blob: "blob13",
    cap: 8,
};
/// Feed readers (blob14): stats.mjs writes at most 10 names (9 known and "other"), so all fit
/// and a feed never has an `(other)` row.
pub const FEED: Dim = Dim {
    kind: "feed",
    blob: "blob14",
    cap: 10,
};
/// Paths a day maps to posts, most viewed first; views on the rest count site-wide only.
pub const PATH_CAP: u32 = 500;

/// The site row of `day`, plus each breakdown's total (`t_<kind>`, views with a non-empty key)
/// that its `(other)` row is the rest of.
#[must_use]
pub fn site(ds: &Dataset, day: Day, final_day: bool) -> String {
    let mut totals = String::new();
    for d in DIMS.iter().chain([&SEARCH]) {
        let _ = write!(
            totals,
            ", sumIf(_sample_interval, blob1 = 'view' AND {} != '') AS t_{}",
            d.blob, d.kind
        );
    }
    format!(
        "SELECT sumIf(_sample_interval, blob1 = 'view') AS views, {v} AS visitors, {DEPTH}, \
         max(_sample_interval) AS sample{totals}, \
         sumIf(_sample_interval, blob1 = 'view' AND blob13 != '' AND double6 = 1) AS t_search_zero \
         FROM {ds} WHERE {r} AND {READS} FORMAT JSON",
        v = visitors(final_day, false),
        ds = ds.name(),
        r = on(day),
    )
}

/// Per path: the same columns as [`site`] (visitors per post for today), most viewed first.
#[must_use]
pub fn paths(ds: &Dataset, day: Day, final_day: bool) -> String {
    format!(
        "SELECT blob2 AS path, sumIf(_sample_interval, blob1 = 'view') AS views, {v} AS visitors, {DEPTH} \
         FROM {ds} WHERE {r} AND {READS} GROUP BY path ORDER BY views DESC, path LIMIT {PATH_CAP} FORMAT JSON",
        v = visitors(final_day, true),
        ds = ds.name(),
        r = on(day),
    )
}

/// The top keys of one view-point breakdown (`dim` from [`DIMS`], or [`SEARCH`] /
/// [`SEARCH_ZERO`]). Empty keys are left out (no referrer, no campaign).
#[must_use]
pub fn breakdown(ds: &Dataset, day: Day, dim: Dim, final_day: bool) -> String {
    let (extra, having) = match dim.kind {
        "search" => ("", " HAVING views >= 2"),
        "search_zero" => (" AND double6 = 1", " HAVING views >= 2"),
        _ => ("", ""),
    };
    format!(
        "SELECT {b} AS k, sum(_sample_interval) AS views, {v} AS visitors FROM {ds} \
         WHERE {r} AND blob1 = 'view' AND {b} != ''{extra} GROUP BY k{having} \
         ORDER BY views DESC, k LIMIT {cap} FORMAT JSON",
        b = dim.blob,
        v = visitors(final_day, false),
        ds = ds.name(),
        r = on(day),
        cap = dim.cap,
    )
}

/// Feed fetches per reader, with the latest subscriber count the reader claimed that day.
#[must_use]
pub fn feed(ds: &Dataset, day: Day) -> String {
    format!(
        "SELECT blob14 AS k, sum(_sample_interval) AS views, argMax(double7, timestamp) AS subscribers \
         FROM {ds} WHERE {r} AND blob1 = 'feed' GROUP BY k ORDER BY views DESC, k LIMIT {cap} FORMAT JSON",
        ds = ds.name(),
        r = on(day),
        cap = FEED.cap,
    )
}

/// Points per day in `[from, to)`: a day without a row has no points at all.
#[must_use]
pub fn day_points(ds: &Dataset, from: Day, to: Day) -> String {
    format!(
        "SELECT toStartOfInterval(timestamp, INTERVAL '1' DAY) AS day, count() AS points \
         FROM {ds} WHERE {r} GROUP BY day ORDER BY day FORMAT JSON",
        ds = ds.name(),
        r = range(from, to),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-27.
    const D: Day = Day(20_784);

    fn ds() -> Dataset {
        Dataset::from_marker("ab12").expect("valid")
    }

    #[test]
    fn days_round_trip() {
        assert_eq!(D.to_string(), "2026-11-27");
        assert_eq!(Day::parse("2026-11-27"), Some(D));
        assert_eq!(Day::parse("2026-11-27 00:00:00"), Some(D));
        assert_eq!(Day::parse("2026-11-27T00:00:00Z"), Some(D));
        assert_eq!(Day::from_ms(1_795_737_600_000), D);
        assert_eq!(Day::from_ms(1_795_737_600_000 - 1), D.minus(1));
        assert_eq!(Day(0).to_string(), "1970-01-01");
        assert_eq!(
            Day::parse("2024-02-29").map(|d| d.to_string()).as_deref(),
            Some("2024-02-29")
        );
        for bad in [
            "2026-02-30",
            "2026-13-01",
            "2026-1-01",
            "x026-11-27",
            "2026-11-27x",
            "",
        ] {
            assert_eq!(Day::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn dataset_names_are_plain_identifiers() {
        assert_eq!(ds().name(), "plumblog_ab12");
        for bad in ["", "AB", "a-b", "a b", "a;DROP", &"a".repeat(65)] {
            assert_eq!(Dataset::from_marker(bad), None, "{bad}");
        }
    }

    #[test]
    fn quoting_doubles_quotes_and_backslashes_and_refuses_controls() {
        assert_eq!(quote("/it's\\x").as_deref(), Some("'/it''s\\\\x'"));
        assert_eq!(quote("/a\nb"), None);
        assert_eq!(quote("/a\u{0}b"), None);
        assert_eq!(quote(&"a".repeat(1025)), None);
    }

    #[test]
    fn the_live_and_post_queries_are_pinned() {
        assert_eq!(
            live(&ds()),
            "SELECT count(DISTINCT index1) AS visitors, max(_sample_interval) AS sample FROM plumblog_ab12 \
             WHERE timestamp > now() - INTERVAL '5' MINUTE AND (blob1 = 'view' OR blob1 = 'depth') FORMAT JSON"
        );
        let paths = vec!["'/a'".to_owned(), "'/it''s'".to_owned()];
        let q = post_breakdown(&ds(), D, D.next(), "country", &paths).expect("a dimension");
        assert_eq!(
            q,
            "SELECT blob9 AS k, sum(_sample_interval) AS views, count(DISTINCT index1) AS visitors FROM plumblog_ab12 \
             WHERE timestamp >= toDateTime('2026-11-27 00:00:00') AND timestamp < toDateTime('2026-11-29 00:00:00') \
             AND blob1 = 'view' AND (blob2 = '/a' OR blob2 = '/it''s') AND blob9 != '' GROUP BY k \
             ORDER BY views DESC, k LIMIT 15 FORMAT JSON"
        );
        assert_eq!(post_breakdown(&ds(), D, D, "nope", &paths), None);
        assert_eq!(post_breakdown(&ds(), D, D, "ref", &[]), None);
    }

    #[test]
    fn the_site_query_is_pinned() {
        let q = site(&ds(), D, true);
        assert!(q.starts_with(
            "SELECT sumIf(_sample_interval, blob1 = 'view') AS views, count(DISTINCT index1) AS visitors, \
             sumIf(_sample_interval, blob1 = 'depth' AND double3 = 0) AS depth_views, "
        ), "{q}");
        assert!(q.contains(", max(_sample_interval) AS sample, sumIf(_sample_interval, blob1 = 'view' AND blob4 != '') AS t_channel, "), "{q}");
        assert!(q.contains("AS t_search, sumIf(_sample_interval, blob1 = 'view' AND blob13 != '' AND double6 = 1) AS t_search_zero"), "{q}");
        assert!(q.ends_with(
            "FROM plumblog_ab12 WHERE timestamp >= toDateTime('2026-11-27 00:00:00') \
             AND timestamp < toDateTime('2026-11-28 00:00:00') AND (blob1 = 'view' OR blob1 = 'depth') FORMAT JSON"
        ), "{q}");
        assert!(site(&ds(), D, false).contains("sum(double1 * _sample_interval) AS visitors"));
    }

    #[test]
    fn the_path_breakdown_feed_and_day_queries_are_pinned() {
        let p = paths(&ds(), D, false);
        assert!(p.starts_with("SELECT blob2 AS path, sumIf(_sample_interval, blob1 = 'view') AS views, sum(double2 * _sample_interval) AS visitors, "), "{p}");
        assert!(
            p.ends_with("GROUP BY path ORDER BY views DESC, path LIMIT 500 FORMAT JSON"),
            "{p}"
        );
        assert_eq!(
            breakdown(&ds(), D, DIMS[1], true),
            "SELECT blob5 AS k, sum(_sample_interval) AS views, count(DISTINCT index1) AS visitors FROM plumblog_ab12 \
             WHERE timestamp >= toDateTime('2026-11-27 00:00:00') AND timestamp < toDateTime('2026-11-28 00:00:00') \
             AND blob1 = 'view' AND blob5 != '' GROUP BY k ORDER BY views DESC, k LIMIT 15 FORMAT JSON"
        );
        let z = breakdown(&ds(), D, SEARCH_ZERO, true);
        assert!(
            z.contains("AND blob13 != '' AND double6 = 1 GROUP BY k HAVING views >= 2 ORDER BY"),
            "{z}"
        );
        assert_eq!(
            feed(&ds(), D),
            "SELECT blob14 AS k, sum(_sample_interval) AS views, argMax(double7, timestamp) AS subscribers \
             FROM plumblog_ab12 WHERE timestamp >= toDateTime('2026-11-27 00:00:00') AND timestamp < toDateTime('2026-11-28 00:00:00') \
             AND blob1 = 'feed' GROUP BY k ORDER BY views DESC, k LIMIT 10 FORMAT JSON"
        );
        assert_eq!(
            day_points(&ds(), D.minus(6), D.next()),
            "SELECT toStartOfInterval(timestamp, INTERVAL '1' DAY) AS day, count() AS points FROM plumblog_ab12 \
             WHERE timestamp >= toDateTime('2026-11-21 00:00:00') AND timestamp < toDateTime('2026-11-28 00:00:00') \
             GROUP BY day ORDER BY day FORMAT JSON"
        );
    }

    #[test]
    fn only_documented_functions_appear() {
        const ALLOWED: [&str; 12] = [
            "count",
            "sum",
            "min",
            "max",
            "countIf",
            "sumIf",
            "if",
            "quantileExactWeighted",
            "argMax",
            "toStartOfInterval",
            "toDateTime",
            "now",
        ];
        let mut all = vec![
            site(&ds(), D, true),
            site(&ds(), D, false),
            paths(&ds(), D, true),
            feed(&ds(), D),
            day_points(&ds(), D, D.next()),
        ];
        all.extend(
            DIMS.iter()
                .chain([&SEARCH, &SEARCH_ZERO])
                .map(|d| breakdown(&ds(), D, *d, true)),
        );
        for q in all {
            let b = q.as_bytes();
            for (i, _) in q.match_indices('(') {
                let start = q[..i]
                    .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .map_or(0, |s| s + 1);
                let name = &q[start..i];
                // `)(`: quantileExactWeighted's argument list; `(` after a space: grouping.
                if name.is_empty() {
                    assert!(
                        i == 0 || b[i - 1] == b' ' || b[i - 1] == b')' || b[i - 1] == b'(',
                        "{q}"
                    );
                    continue;
                }
                assert!(ALLOWED.contains(&name), "{name} in {q}");
            }
            for kw in [" UNION ", " JOIN ", "WITH "] {
                assert!(!q.contains(kw), "{kw} in {q}");
            }
        }
    }
}
