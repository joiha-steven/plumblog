//! The pure parts of the analytics reads (`read.rs`): the day range, rows from D1 and from live
//! days merged into totals, top posts and top keys.

use std::collections::BTreeMap;

use super::rows::OTHER;
use super::sql::Day;

/// The longest range a read answers, in days.
pub const MAX_DAYS: i64 = 400;
/// The range when the caller names none: the last 7 days, today included.
pub const DEFAULT_DAYS: i64 = 7;
/// Keys kept per breakdown and posts in the top list.
pub const TOP: usize = 20;

/// An inclusive range of UTC days.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub from: Day,
    pub to: Day,
}

impl Range {
    /// The range a request asks for. Absent `to` is today; absent `from` is [`DEFAULT_DAYS`]
    /// ending at `to`.
    ///
    /// # Errors
    /// The field at fault and what is wrong with it: a date that is not `YYYY-MM-DD`, `to`
    /// after today, `from` after `to`, or more than [`MAX_DAYS`] days.
    pub fn parse(
        from: Option<&str>,
        to: Option<&str>,
        today: Day,
    ) -> Result<Self, (&'static str, &'static str)> {
        let date = |field: &'static str, v: &str| {
            Some(v)
                .filter(|v| v.len() == 10)
                .and_then(Day::parse)
                .ok_or((field, "a day as YYYY-MM-DD"))
        };
        let to = to.map_or(Ok(today), |v| date("to", v))?;
        let from = match from {
            Some(v) => date("from", v)?,
            None => to.minus(DEFAULT_DAYS - 1),
        };
        if to > today {
            return Err(("to", "not after today (UTC)"));
        }
        if from > to {
            return Err(("from", "not after to"));
        }
        if to.0 - from.0 + 1 > MAX_DAYS {
            return Err(("from", "at most 400 days before to"));
        }
        Ok(Self { from, to })
    }

    #[must_use]
    pub fn len(&self) -> i64 {
        self.to.0 - self.from.0 + 1
    }

    /// The same number of days, ending the day before this one starts.
    #[must_use]
    pub fn prev(&self) -> Self {
        Self {
            from: self.from.minus(self.len()),
            to: self.from.minus(1),
        }
    }

    #[must_use]
    pub fn contains(&self, d: Day) -> bool {
        self.from <= d && d <= self.to
    }

    pub fn days(&self) -> impl Iterator<Item = Day> {
        (self.from.0..=self.to.0).map(Day)
    }
}

/// One `stats_daily` row, or a live day's row of the same shape.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub kind: String,
    pub key: String,
    pub visitors: i64,
    pub views: i64,
    pub depth_views: i64,
    pub reached: [i64; 4],
    pub median: Option<i64>,
}

/// A figure of a range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub visitors: i64,
    pub views: i64,
    pub depth_views: i64,
    pub reached: [i64; 4],
    pub median: Option<i64>,
}

/// The median of `(value, weight)` pairs as `quantileExactWeighted(0.5)` takes it: the first
/// value, ascending, whose running weight reaches half the total (rounded up). `None` when
/// there is no weight.
#[must_use]
pub fn weighted_median(mut items: Vec<(i64, i64)>) -> Option<i64> {
    items.retain(|(_, w)| *w > 0);
    items.sort_unstable();
    let total: i64 = items.iter().map(|(_, w)| w).sum();
    let need = (total + 1) / 2;
    let mut seen = 0;
    items.into_iter().find_map(|(v, w)| {
        seen += w;
        (seen >= need).then_some(v)
    })
}

impl Totals {
    /// The sum of the days' rows. Visitors add up per day, so a reader back on another day
    /// counts again. The engaged median of several days is the views-weighted median of the
    /// days' own medians (the days' hides are gone, so the true median cannot be rebuilt); a
    /// day with no median counts for nothing.
    #[must_use]
    pub fn of(rows: &[&Row]) -> Self {
        let mut t = Self::default();
        for r in rows {
            t.visitors += r.visitors;
            t.views += r.views;
            t.depth_views += r.depth_views;
            for (a, b) in t.reached.iter_mut().zip(r.reached) {
                *a += b;
            }
        }
        t.median = weighted_median(
            rows.iter()
                .filter_map(|r| r.median.map(|m| (m, r.views.max(1))))
                .collect(),
        );
        t
    }
}

/// One key of a breakdown. `visitors` is `None` for `(other)`; for a feed, `visitors` holds the
/// subscribers a reader claimed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bucket {
    pub key: String,
    pub views: i64,
    pub visitors: Option<i64>,
}

/// A kind's keys with their `(views, visitors)`, and the views of its `(other)` rows.
type Acc = (String, BTreeMap<String, (i64, i64)>, i64);

/// Rows `(kind, key, views, visitors)` of every day into the top [`TOP`] keys per kind, the rest
/// (and the days' own `(other)` rows) as one `(other)` bucket last. Visitors add up per key,
/// except a feed's: the largest claim. Kinds come back in order of first appearance.
#[must_use]
pub fn buckets<'a>(
    rows: impl IntoIterator<Item = (&'a str, &'a str, i64, i64)>,
) -> Vec<(String, Vec<Bucket>)> {
    let mut kinds: Vec<Acc> = vec![];
    for (kind, key, views, visitors) in rows {
        let at = kinds.iter().position(|k| k.0 == kind).unwrap_or_else(|| {
            kinds.push((kind.to_owned(), BTreeMap::new(), 0));
            kinds.len() - 1
        });
        let (_, keys, other) = &mut kinds[at];
        if key == OTHER {
            *other += views;
            continue;
        }
        let e = keys.entry(key.to_owned()).or_default();
        e.0 += views;
        e.1 = if kind == "feed" {
            e.1.max(visitors)
        } else {
            e.1 + visitors
        };
    }
    kinds
        .into_iter()
        .map(|(kind, keys, mut other)| {
            let mut all: Vec<(String, (i64, i64))> = keys.into_iter().collect();
            all.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
            other += all.iter().skip(TOP).map(|(_, v)| v.0).sum::<i64>();
            let mut out: Vec<Bucket> = all
                .into_iter()
                .take(TOP)
                .map(|(key, (views, visitors))| Bucket {
                    key,
                    views,
                    visitors: Some(visitors),
                })
                .collect();
            if other > 0 {
                out.push(Bucket {
                    key: OTHER.to_owned(),
                    views: other,
                    visitors: None,
                });
            }
            (kind, out)
        })
        .collect()
}

/// A post's figures over a range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PostSum {
    pub views: i64,
    pub visitors: i64,
    pub depth_views: i64,
    pub reached_100: i64,
}

/// Posts by views, most first (ties: lowest id), at most [`TOP`].
#[must_use]
pub fn top_posts(sums: impl IntoIterator<Item = (i64, PostSum)>) -> Vec<(i64, PostSum)> {
    let mut by: BTreeMap<i64, PostSum> = BTreeMap::new();
    for (id, s) in sums {
        let e = by.entry(id).or_default();
        e.views += s.views;
        e.visitors += s.visitors;
        e.depth_views += s.depth_views;
        e.reached_100 += s.reached_100;
    }
    let mut all: Vec<_> = by.into_iter().collect();
    all.sort_by(|a, b| b.1.views.cmp(&a.1.views).then(a.0.cmp(&b.0)));
    all.truncate(TOP);
    all
}

/// Each post with its title; a post that no longer exists has none (never an empty string).
pub fn with_titles(
    top: Vec<(i64, PostSum)>,
    titles: &BTreeMap<i64, String>,
) -> Vec<(i64, Option<String>, PostSum)> {
    top.into_iter()
        .map(|(id, s)| (id, titles.get(&id).cloned(), s))
        .collect()
}

/// The past days of a range with no `site` row, as `(pending, unrecorded)`: a day the rollup
/// still looks back over will be rolled up (pending); an older one never will, so reads say it
/// has no record rather than wait for it.
pub fn missing_days(
    days: impl Iterator<Item = Day>,
    today: Day,
    present: impl Fn(Day) -> bool,
) -> (Vec<Day>, Vec<Day>) {
    let oldest = today.minus(super::rollup::BACKFILL_DAYS);
    days.filter(|d| *d != today && !present(*d))
        .partition(|d| *d >= oldest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deleted_post_has_no_title() {
        let sum = || PostSum {
            views: 1,
            visitors: 1,
            depth_views: 0,
            reached_100: 0,
        };
        let titles = BTreeMap::from([(1, "Alpha".to_owned())]);
        let rows = with_titles(vec![(1, sum()), (2, sum())], &titles);
        assert_eq!(rows[0].1.as_deref(), Some("Alpha"));
        assert_eq!(rows[1].1, None);
    }

    #[test]
    fn a_day_older_than_the_backfill_window_is_unrecorded_not_pending() {
        let days = (TODAY.0 - 9..=TODAY.0).map(Day);
        let (pending, unrecorded) = missing_days(days, TODAY, |d| d == TODAY.minus(3));
        let ids = |v: Vec<Day>| v.into_iter().map(|d| d.0).collect::<Vec<_>>();
        // Window: today-7 .. today-1 (minus the rolled-up today-3); today itself is neither.
        assert_eq!(
            ids(pending),
            vec![20_783, 20_784, 20_785, 20_786, 20_788, 20_789]
        );
        assert_eq!(ids(unrecorded), vec![20_781, 20_782]);
    }

    /// 2026-12-03.
    const TODAY: Day = Day(20_790);

    fn range(from: Option<&str>, to: Option<&str>) -> Result<Range, (&'static str, &'static str)> {
        Range::parse(from, to, TODAY)
    }

    #[test]
    fn a_missing_range_is_the_last_seven_days() {
        let r = range(None, None).expect("default");
        assert_eq!(
            (r.from.to_string(), r.to.to_string()),
            ("2026-11-27".into(), "2026-12-03".into())
        );
        assert_eq!(r.len(), 7);
        let r = range(None, Some("2026-11-10")).expect("only to");
        assert_eq!(
            (r.from.to_string(), r.to.to_string()),
            ("2026-11-04".into(), "2026-11-10".into())
        );
        let r = range(Some("2026-12-01"), None).expect("only from");
        assert_eq!((r.len(), r.to), (3, TODAY));
    }

    #[test]
    fn the_previous_period_is_as_long_and_adjacent() {
        let r = range(Some("2026-11-28"), Some("2026-12-03")).expect("six days");
        let p = r.prev();
        assert_eq!(
            (p.from.to_string(), p.to.to_string()),
            ("2026-11-22".into(), "2026-11-27".into())
        );
        assert_eq!(p.len(), r.len());
        let one = range(Some("2026-12-03"), Some("2026-12-03"))
            .expect("one day")
            .prev();
        assert_eq!(one.from.to_string(), "2026-12-02");
        assert_eq!(one.len(), 1);
    }

    #[test]
    fn bad_ranges_name_the_field() {
        let bad = |from, to| range(from, to).expect_err("refused").0;
        assert_eq!(bad(Some("2026-12-1"), None), "from");
        assert_eq!(bad(None, Some("yesterday")), "to");
        assert_eq!(bad(Some("2026-12-03 00:00:00"), None), "from");
        assert_eq!(bad(Some("2026-02-30"), None), "from");
        assert_eq!(bad(None, Some("2026-12-04")), "to");
        assert_eq!(bad(Some("2026-12-03"), Some("2026-12-02")), "from");
        // 400 days fit, 401 do not.
        assert!(range(Some("2025-11-00"), None).is_err());
        assert_eq!(
            range(Some("2025-10-30"), Some("2026-12-03"))
                .expect("400")
                .len(),
            400
        );
        assert_eq!(bad(Some("2025-10-29"), Some("2026-12-03")), "from");
    }

    #[test]
    fn the_median_of_medians_weighs_each_day_by_its_views() {
        assert_eq!(weighted_median(vec![]), None);
        assert_eq!(weighted_median(vec![(500, 0)]), None);
        assert_eq!(
            weighted_median(vec![(900, 1), (100, 1), (500, 1)]),
            Some(500)
        );
        // 10 views at 100 ms outweigh 1 view at 9000 ms and 1 at 50 ms.
        assert_eq!(
            weighted_median(vec![(9000, 1), (100, 10), (50, 1)]),
            Some(100)
        );
        // An even split takes the lower value, as quantileExactWeighted does.
        assert_eq!(weighted_median(vec![(1, 2), (2, 2)]), Some(1));
    }

    fn row(views: i64, visitors: i64, median: Option<i64>) -> Row {
        Row {
            kind: "site".into(),
            views,
            visitors,
            depth_views: views / 2,
            reached: [views, views / 2, 1, 0],
            median,
            ..Row::default()
        }
    }

    #[test]
    fn totals_add_days_and_take_the_weighted_median() {
        let (a, b, c) = (
            row(10, 4, Some(100)),
            row(1, 1, Some(9000)),
            row(5, 2, None),
        );
        let t = Totals::of(&[&a, &b, &c]);
        assert_eq!((t.visitors, t.views, t.depth_views), (7, 16, 7));
        assert_eq!(t.reached, [16, 7, 3, 0]);
        assert_eq!(t.median, Some(100), "the no-median day counts for nothing");
        assert_eq!(Totals::of(&[]), Totals::default());
        assert_eq!(Totals::of(&[&row(3, 1, None)]).median, None);
    }

    #[test]
    fn buckets_sum_keys_and_fold_the_rest_into_other() {
        let mut rows: Vec<(String, i64, i64)> =
            (0..25).map(|i| (format!("k{i:02}"), 100 - i, 1)).collect();
        rows.push(("k00".into(), 5, 2));
        let mut input: Vec<(&str, &str, i64, i64)> = rows
            .iter()
            .map(|(k, v, u)| ("ref", k.as_str(), *v, *u))
            .collect();
        input.push(("ref", "(other)", 7, 0));
        input.push(("channel", "direct", 3, 2));
        let out = buckets(input);
        assert_eq!(out[0].0, "ref");
        let ref_ = &out[0].1;
        assert_eq!(ref_.len(), TOP + 1);
        assert_eq!(
            ref_[0],
            Bucket {
                key: "k00".into(),
                views: 105,
                visitors: Some(3)
            }
        );
        // k20..k24 (80..76) fall past the top 20, plus the stored (other) 7.
        let rest: i64 = (20..25).map(|i| 100 - i).sum::<i64>() + 7;
        assert_eq!(
            ref_[TOP],
            Bucket {
                key: "(other)".into(),
                views: rest,
                visitors: None
            }
        );
        assert_eq!(
            out[1].1,
            vec![Bucket {
                key: "direct".into(),
                views: 3,
                visitors: Some(2)
            }]
        );
    }

    #[test]
    fn a_feed_keeps_its_largest_subscriber_claim_and_no_other_without_a_rest() {
        let out = buckets([
            ("feed", "Feedly", 2, 5),
            ("feed", "Feedly", 3, 9),
            ("feed", "Feedly", 1, 7),
        ]);
        assert_eq!(
            out[0].1,
            vec![Bucket {
                key: "Feedly".into(),
                views: 6,
                visitors: Some(9)
            }]
        );
    }

    #[test]
    fn top_posts_sort_by_views_then_id_and_stop_at_twenty() {
        let sum = |views| PostSum {
            views,
            visitors: 1,
            depth_views: 1,
            reached_100: 1,
        };
        let mut input: Vec<(i64, PostSum)> = (1..=25).map(|id| (id, sum(id))).collect();
        input.push((3, sum(100)));
        input.push((26, sum(25)));
        let out = top_posts(input);
        assert_eq!(out.len(), TOP);
        assert_eq!(out[0].0, 3);
        assert_eq!(
            out[0].1,
            PostSum {
                views: 103,
                visitors: 2,
                depth_views: 2,
                reached_100: 2
            }
        );
        // Views 25: post 25 before post 26.
        assert_eq!((out[1].0, out[2].0), (25, 26));
    }
}
