//! Pure parts of a day's `stats_daily` rows (`migrations/0013_stats.sql`): query answers to rows,
//! top N with one `(other)` row, and reader paths to the posts they show.

use std::collections::BTreeMap;

use super::client::{AeRow, count, num, text};
use super::sql::{DIMS, Dim, FEED, SEARCH, SEARCH_ZERO};
use crate::pages::routes::{Route, parse};

/// The key of a breakdown's rest; the API reports its visitors as unknown.
pub const OTHER: &str = "(other)";

/// One `stats_daily` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DailyRow {
    pub kind: &'static str,
    pub key: String,
    pub visitors: i64,
    pub views: i64,
    pub depth_views: i64,
    /// Views whose depth reached 25, 50, 75 and 100 % of the post body.
    pub reached: [i64; 4],
    pub engaged_ms_median: Option<i64>,
}

impl DailyRow {
    fn counts(kind: &'static str, key: String, visitors: i64, views: i64) -> Self {
        Self {
            kind,
            key,
            visitors,
            views,
            depth_views: 0,
            reached: [0; 4],
            engaged_ms_median: None,
        }
    }

    /// Views, visitors and read-through columns of a site or path answer row.
    fn reads(kind: &'static str, key: String, r: &AeRow) -> Self {
        Self {
            kind,
            key,
            visitors: count(r, "visitors"),
            views: count(r, "views"),
            depth_views: count(r, "depth_views"),
            reached: [
                count(r, "reached_25"),
                count(r, "reached_50"),
                count(r, "reached_75"),
                count(r, "reached_100"),
            ],
            engaged_ms_median: median(r),
        }
    }
}

/// The engaged median, or `None` when no hide had engaged time (the quantile is then 0).
fn median(r: &AeRow) -> Option<i64> {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "milliseconds of one day at most"
    )]
    (count(r, "engaged_n") > 0)
        .then(|| num(r, "engaged_ms").map(|m| m.round() as i64))
        .flatten()
}

/// Most site-wide rows one day writes: site, sampled, and every breakdown at its cap plus its
/// `(other)` (feed has none, [`FEED`]). The design bounds it at 124 (docs/ARCHITECTURE.md,
/// Analytics, Storage).
pub const MAX_SITE_ROWS: u32 = {
    let mut n = 2 + FEED.cap + SEARCH.cap + 1 + SEARCH_ZERO.cap + 1;
    let mut i = 0;
    while i < DIMS.len() {
        n += DIMS[i].cap + 1;
        i += 1;
    }
    n
};
const _: () = assert!(
    MAX_SITE_ROWS == 124,
    "site-wide rows differ from the design's 124"
);

/// A breakdown's rows: the top keys as answered (already capped), then the rest of `total`
/// as one `(other)` row when there is a rest.
#[must_use]
pub fn top(dim: Dim, rows: &[AeRow], total: i64) -> Vec<DailyRow> {
    let mut out: Vec<DailyRow> = rows
        .iter()
        .take(dim.cap as usize)
        // A reader can send any search term or utm value, "(other)" included: kept as a key it
        // would collide with the rest's row on the table's primary key and fail the whole day.
        .filter(|r| !text(r, "k").is_empty() && text(r, "k") != OTHER)
        .map(|r| {
            DailyRow::counts(
                dim.kind,
                text(r, "k").to_owned(),
                count(r, "visitors"),
                count(r, "views"),
            )
        })
        .collect();
    let shown: i64 = out.iter().map(|r| r.views).sum();
    if total > shown {
        out.push(DailyRow::counts(
            dim.kind,
            OTHER.to_owned(),
            0,
            total - shown,
        ));
    }
    out
}

/// Feed rows: fetches as views, the latest claimed subscriber count as visitors.
#[must_use]
pub fn feeds(rows: &[AeRow]) -> Vec<DailyRow> {
    rows.iter()
        .take(FEED.cap as usize)
        .filter(|r| !text(r, "k").is_empty())
        .map(|r| {
            DailyRow::counts(
                FEED.kind,
                text(r, "k").to_owned(),
                count(r, "subscribers"),
                count(r, "views"),
            )
        })
        .collect()
}

/// The `site` row (always written: it marks the day done) and `sampled` (the largest sample
/// interval, only when Analytics Engine sampled the day).
#[must_use]
pub fn site(r: Option<&AeRow>) -> Vec<DailyRow> {
    let Some(r) = r else {
        return vec![DailyRow::counts("site", String::new(), 0, 0)];
    };
    let mut out = vec![DailyRow::reads("site", String::new(), r)];
    let sample = count(r, "sample");
    if sample > 1 {
        out.push(DailyRow::counts("sampled", String::new(), 0, sample));
    }
    out
}

/// One row per post from the path rows (`ids[i]` the post of `paths[i]`). A post read under
/// several paths that day (an old URL that redirects) adds them up: its visitors may then
/// count one reader twice, and its median is the median of the path with the most engaged
/// hides (medians do not add).
#[must_use]
pub fn posts(paths: &[AeRow], ids: &[Option<i64>]) -> Vec<DailyRow> {
    let mut by: BTreeMap<i64, (DailyRow, i64)> = BTreeMap::new();
    for (r, id) in paths.iter().zip(ids) {
        let Some(id) = *id else { continue };
        let row = DailyRow::reads("post", id.to_string(), r);
        let weight = count(r, "engaged_n");
        match by.get_mut(&id) {
            None => {
                by.insert(id, (row, weight));
            }
            Some((acc, best)) => {
                acc.visitors += row.visitors;
                acc.views += row.views;
                acc.depth_views += row.depth_views;
                for (a, b) in acc.reached.iter_mut().zip(row.reached) {
                    *a += b;
                }
                if weight > *best {
                    acc.engaged_ms_median = row.engaged_ms_median;
                    *best = weight;
                }
            }
        }
    }
    by.into_values().map(|(r, _)| r).collect()
}

/// What the site's language settings say about a path.
pub struct Langs<'a> {
    pub default: &'a str,
    /// `multilang` off: every post stands at `/<slug>`, whatever its language.
    pub one_language: bool,
    /// Every stored site language, the default first.
    pub stored: &'a [String],
}

/// Where a path may lead: posts by `(lang, slug)` in order of preference, and the spellings a
/// redirect from it may be stored under (`/<lang>/<encoded slug>` for a renamed post; the path
/// itself for one the owner added).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Candidates {
    pub posts: Vec<(String, String)>,
    pub redirects: Vec<String>,
}

/// The candidates of `path` (as the beacon sent it: percent-encoded, no query).
#[must_use]
pub fn candidates(path: &str, langs: &Langs<'_>) -> Candidates {
    let mut c = Candidates::default();
    if path.len() > 1024 || path.chars().any(char::is_control) {
        return c;
    }
    c.redirects.push(path.to_owned());
    if let Route::Post { lang, slug } = parse(path) {
        let in_langs: Vec<&str> = match lang.as_deref() {
            Some(l) => vec![l],
            None if langs.one_language => {
                let mut v = vec![langs.default];
                v.extend(
                    langs
                        .stored
                        .iter()
                        .map(String::as_str)
                        .filter(|l| *l != langs.default),
                );
                v
            }
            None => vec![langs.default],
        };
        let enc = plumblog_model::slug::encode_path(&slug);
        for l in in_langs {
            c.posts.push((l.to_owned(), slug.clone()));
            let spelled = format!("/{l}/{enc}");
            if !c.redirects.contains(&spelled) {
                c.redirects.push(spelled);
            }
        }
    }
    c
}

/// The post of each path: its own `(lang, slug)` first, else the first redirect's target.
/// `post` finds a post id by `(lang, slug)`, `redirect` a target by spelling.
#[must_use]
pub fn resolve<'a>(
    cands: &'a [Candidates],
    langs: &Langs<'_>,
    post: &dyn Fn(&str, &str) -> Option<i64>,
    redirect: &dyn Fn(&str) -> Option<&'a str>,
) -> Vec<Option<i64>> {
    let direct = |c: &Candidates| c.posts.iter().find_map(|(l, s)| post(l, s));
    cands
        .iter()
        .map(|c| {
            direct(c).or_else(|| {
                let to = c.redirects.iter().find_map(|p| redirect(p))?;
                direct(&candidates(to, langs))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(v: &serde_json::Value) -> AeRow {
        v.as_object().expect("object").clone()
    }

    #[test]
    fn site_rows_are_the_designs_124() {
        assert_eq!(MAX_SITE_ROWS, 124);
    }

    #[test]
    fn top_adds_the_rest_as_other() {
        let dim = Dim {
            kind: "ref",
            blob: "blob5",
            cap: 2,
        };
        let rows = [
            row(&json!({"k": "a.com", "views": "5", "visitors": "4"})),
            row(&json!({"k": "b.com", "views": 3, "visitors": 3})),
            row(&json!({"k": "c.com", "views": 1, "visitors": 1})),
        ];
        let out = top(dim, &rows, 10);
        assert_eq!(out.len(), 3);
        assert_eq!(
            (out[0].key.as_str(), out[0].views, out[0].visitors),
            ("a.com", 5, 4)
        );
        assert_eq!(
            (out[2].key.as_str(), out[2].views, out[2].visitors),
            (OTHER, 2, 0)
        );
        assert_eq!(top(dim, &rows[..2], 8).len(), 2, "no rest, no (other)");
    }

    #[test]
    fn a_reader_sent_other_key_joins_the_rest_instead_of_colliding() {
        let dim = Dim {
            kind: "search",
            blob: "blob13",
            cap: 2,
        };
        let rows = [
            row(&json!({"k": OTHER, "views": 2, "visitors": 2})),
            row(&json!({"k": "x", "views": 2, "visitors": 1})),
        ];
        let out = top(dim, &rows, 5);
        let keys: Vec<&str> = out.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, ["x", OTHER], "one (other) row: the primary key holds");
        assert_eq!(out[1].views, 3);
    }

    #[test]
    fn a_day_without_points_is_one_site_row() {
        assert_eq!(
            site(None),
            vec![DailyRow::counts("site", String::new(), 0, 0)]
        );
        let r = row(
            &json!({"views": "7", "visitors": "3", "sample": 4, "engaged_n": "0", "engaged_ms": 0}),
        );
        let out = site(Some(&r));
        assert_eq!(out[0].engaged_ms_median, None);
        assert_eq!((out[1].kind, out[1].views), ("sampled", 4));
    }

    #[test]
    fn a_post_read_under_two_paths_adds_them() {
        let a = row(
            &json!({"views": "3", "visitors": "2", "depth_views": "2", "reached_25": "2", "engaged_n": "1", "engaged_ms": 900}),
        );
        let b = row(
            &json!({"views": "1", "visitors": "1", "depth_views": "1", "reached_25": "1", "engaged_n": "2", "engaged_ms": 4000}),
        );
        let out = posts(&[a.clone(), b, a], &[Some(7), Some(7), None]);
        assert_eq!(out.len(), 1);
        assert_eq!(
            (
                out[0].key.as_str(),
                out[0].views,
                out[0].visitors,
                out[0].reached[0]
            ),
            ("7", 4, 3, 3)
        );
        assert_eq!(out[0].engaged_ms_median, Some(4000));
    }

    #[test]
    fn paths_map_to_posts_by_language_and_redirects() {
        let stored = ["en".to_owned(), "vi".to_owned()];
        let multi = Langs {
            default: "en",
            one_language: false,
            stored: &stored,
        };
        let c = candidates("/hello", &multi);
        assert_eq!(c.posts, [("en".to_owned(), "hello".to_owned())]);
        assert_eq!(c.redirects, ["/hello", "/en/hello"]);
        let c = candidates("/vi/xin-ch%C3%A0o", &multi);
        assert_eq!(c.posts, [("vi".to_owned(), "xin-ch\u{e0}o".to_owned())]);
        assert_eq!(c.redirects, ["/vi/xin-ch%C3%A0o"]);
        let one = Langs {
            default: "en",
            one_language: true,
            stored: &stored,
        };
        assert_eq!(
            candidates("/hello", &one).posts.len(),
            2,
            "any stored language at the root"
        );
        assert!(candidates("/tag/x", &multi).posts.is_empty());
        assert_eq!(
            candidates("/tag/x", &multi).redirects,
            ["/tag/x"],
            "an owner redirect may start anywhere"
        );
        assert_eq!(candidates("/a\nb", &multi), Candidates::default());

        let all = [
            candidates("/hello", &multi),
            candidates("/old", &multi),
            candidates("/", &multi),
        ];
        let post = |l: &str, s: &str| (l == "en" && s == "hello").then_some(3);
        let redirect = |p: &str| (p == "/en/old").then_some("/en/hello");
        assert_eq!(
            resolve(&all, &multi, &post, &redirect),
            [Some(3), Some(3), None]
        );
    }
}
