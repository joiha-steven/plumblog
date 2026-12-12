//! Analytics reads (docs/ARCHITECTURE.md, Analytics): fixed SQL to the Analytics Engine SQL
//! API ([`client`], [`sql`]), one UTC day's `stats_daily` rows ([`day_rows`]), and the nightly
//! rollup and salt cleanup ([`rollup`]). Collection is JS (crates/worker/js/stats.mjs).

pub mod client;
pub mod merge;
pub mod read;
pub mod rollup;
pub mod rows;
pub mod sql;

use std::collections::HashMap;

use plumblog_model::Result;

use crate::d1::{D1Store, Stmt, int, opt_int, text};
use client::{AeError, Client, count, text as col};
use rows::{Candidates, DailyRow, Langs};
use sql::{DIMS, Day, SEARCH, SEARCH_ZERO};

/// Why a day's rows could not be computed.
#[derive(Debug)]
pub enum StatsError {
    Ae(AeError),
    Store(plumblog_model::Error),
}

impl StatsError {
    /// The code a read's `error` field and the log carry: the Analytics Engine's own, or
    /// `stats.store_failed` for D1 and the cache (not the SQL API's fault).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Ae(e) => e.code(),
            Self::Store(_) => "stats.store_failed",
        }
    }
}

impl From<AeError> for StatsError {
    fn from(e: AeError) -> Self {
        Self::Ae(e)
    }
}

impl From<plumblog_model::Error> for StatsError {
    fn from(e: plumblog_model::Error) -> Self {
        Self::Store(e)
    }
}

impl std::fmt::Display for StatsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ae(e) => write!(f, "{e}"),
            Self::Store(e) => write!(f, "stats.store_failed: {e}"),
        }
    }
}

/// Analytics Engine queries [`day_rows`] sends: site, each of [`DIMS`], search, search with no
/// results, feeds, paths.
pub const DAY_QUERIES: u32 = 15;
const _: () = assert!(DAY_QUERIES as usize == 5 + DIMS.len());
/// D1 queries [`day_rows`] makes to match paths to posts (none on a day without paths):
/// settings, redirects, posts.
pub const DAY_LOOKUPS: u32 = 3;

/// The rows of UTC day `day`: site (always), sampled, breakdowns, posts. `final_day` false is
/// today's estimate (visitors from the "first view today" flags). Costs at most
/// [`DAY_QUERIES`] + [`DAY_LOOKUPS`] subrequests; stops at the first failure.
///
/// # Errors
/// The first query that failed.
pub async fn day_rows(
    client: &Client,
    store: &D1Store,
    day: Day,
    final_day: bool,
) -> std::result::Result<Vec<DailyRow>, StatsError> {
    let ds = &client.dataset;
    let site = client.query(&sql::site(ds, day, final_day)).await?;
    let s = site.first();
    let total = |kind: &str| s.map_or(0, |r| count(r, &format!("t_{kind}")));
    let mut out = rows::site(s);
    for dim in DIMS.into_iter().chain([SEARCH, SEARCH_ZERO]) {
        let r = client
            .query(&sql::breakdown(ds, day, dim, final_day))
            .await?;
        out.extend(rows::top(dim, &r, total(dim.kind)));
    }
    out.extend(rows::feeds(&client.query(&sql::feed(ds, day)).await?));
    let paths = client.query(&sql::paths(ds, day, final_day)).await?;
    let ids = post_ids(store, &paths).await?;
    out.extend(rows::posts(&paths, &ids));
    Ok(out)
}

/// The post of each path row (3 queries; none without paths).
async fn post_ids(store: &D1Store, paths: &[client::AeRow]) -> Result<Vec<Option<i64>>> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let s = crate::pages::settings(store).await?;
    let langs = Langs {
        default: &s.lang,
        one_language: s.one_language(),
        stored: &s.stored_languages,
    };
    let cands: Vec<Candidates> = paths
        .iter()
        .map(|r| rows::candidates(col(r, "path"), &langs))
        .collect();
    let from = redirect_spellings(&cands);
    let q = store.stmt(
        "stats.redirects",
        "SELECT from_path, to_path FROM redirects WHERE from_path IN (SELECT value FROM json_each(?1))",
        &[text(&serde_json::to_string(&from).unwrap_or_default())],
    )?;
    let mut redirects: HashMap<String, String> = HashMap::new();
    for mut r in store.rows(q).await? {
        let from = r.text()?;
        redirects.insert(from, r.text()?);
    }
    let pairs = post_pairs(&cands, &redirects, &langs);
    let q = store.stmt(
        "stats.posts",
        "SELECT p.lang, p.slug, p.id FROM json_each(?1) j JOIN posts p \
         ON p.lang = json_extract(j.value, '$[0]') AND p.slug = json_extract(j.value, '$[1]')",
        &[text(&serde_json::to_string(&pairs).unwrap_or_default())],
    )?;
    let mut posts: HashMap<(String, String), i64> = HashMap::new();
    for mut r in store.rows(q).await? {
        let lang = r.text()?;
        let slug = r.text()?;
        posts.insert((lang, slug), r.int()?);
    }
    let post = |l: &str, s: &str| posts.get(&(l.to_owned(), s.to_owned())).copied();
    let redirect = |p: &str| redirects.get(p).map(String::as_str);
    Ok(rows::resolve(&cands, &langs, &post, &redirect))
}

/// Every spelling a redirect may be stored under, for the paths' candidates.
fn redirect_spellings(cands: &[Candidates]) -> Vec<&str> {
    cands
        .iter()
        .flat_map(|c| c.redirects.iter().map(String::as_str))
        .collect()
}

/// The `(lang, slug)` pairs to look up: the paths' own and those a found redirect leads to.
fn post_pairs(
    cands: &[Candidates],
    redirects: &HashMap<String, String>,
    langs: &Langs<'_>,
) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> =
        cands.iter().flat_map(|c| c.posts.iter().cloned()).collect();
    for to in redirects.values() {
        pairs.extend(rows::candidates(to, langs).posts);
    }
    pairs.sort();
    pairs.dedup();
    pairs
}

/// The statements that replace `day`'s rows with `rows` (all in one batch: idempotent).
fn replace_stmts(store: &D1Store, day: Day, rows: &[DailyRow]) -> Result<Vec<Stmt>> {
    let d = day.to_string();
    let mut out = vec![store.stmt(
        "stats.clear_day",
        "DELETE FROM stats_daily WHERE day = ?1",
        &[text(&d)],
    )?];
    for r in rows {
        out.push(store.stmt(
            "stats.put_row",
            "INSERT INTO stats_daily (day, kind, key, visitors, views, depth_views, \
             reached_25, reached_50, reached_75, reached_100, engaged_ms_median) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            &[
                text(&d),
                text(r.kind),
                text(&r.key),
                int(r.visitors)?,
                int(r.views)?,
                int(r.depth_views)?,
                int(r.reached[0])?,
                int(r.reached[1])?,
                int(r.reached[2])?,
                int(r.reached[3])?,
                opt_int(r.engaged_ms_median)?,
            ],
        )?);
    }
    Ok(out)
}

/// Replaces the rows of each `(day, rows)` in one D1 batch (1 subrequest).
///
/// # Errors
/// The batch failed: no day changed.
pub async fn write_days(store: &D1Store, days: &[(Day, Vec<DailyRow>)]) -> Result<()> {
    let mut stmts = vec![];
    for (day, rows) in days {
        stmts.extend(replace_stmts(store, *day, rows)?);
    }
    store.batch("stats.write_days", stmts).await.map(|_| ())
}

#[cfg(test)]
mod code_tests {
    use super::*;

    #[test]
    fn d1_and_cache_failures_are_not_reported_as_the_sql_api_failing() {
        let store = StatsError::Store(crate::d1::storage("stats.cache", "boom"));
        assert_eq!(store.code(), "stats.store_failed");
        assert_eq!(
            StatsError::Ae(AeError::Failed(500, String::new())).code(),
            "stats.sql_failed"
        );
        assert_eq!(
            StatsError::Ae(AeError::TokenRejected(403)).code(),
            "stats.token_rejected"
        );
    }
}

/// CPU of the pure parts of one day's rollup and of a cold site read, for `scripts/perf` (the D1 and fetch calls are I/O
/// and not here; binding statement parameters is JS glue that does not run on the host).
#[cfg(test)]
mod stats_perf {
    use super::*;
    use serde_json::json;

    /// A SQL API answer with `n` rows `{k, views, visitors}`.
    fn answer(n: u32) -> String {
        let data: Vec<_> = (0..n)
            .map(|i| json!({"k": format!("key-{i}.example.com"), "views": (1000 - i).to_string(), "visitors": (500_u32.saturating_sub(i)).to_string()}))
            .collect();
        json!({"data": data}).to_string()
    }

    fn paths_answer(n: u32) -> String {
        let data: Vec<_> = (0..n)
            .map(|i| {
                let path = match i % 3 {
                    0 => format!("/post-number-{i}"),
                    1 => format!("/vi/bai-viet-so-{i}"),
                    _ => format!("/old-path-{i}"),
                };
                json!({"path": path, "views": (900_u32.saturating_sub(i)).to_string(), "visitors": (400_u32.saturating_sub(i)).to_string(),
                  "depth_views": "300", "reached_25": "200", "reached_50": "150", "reached_75": "100",
                  "reached_100": "50", "engaged_n": "40", "engaged_ms": "31000.5"})
            })
            .collect();
        json!({"data": data}).to_string()
    }

    /// The 15 SQL API answers of a day, each at its cap, 500 distinct paths among them.
    fn bodies() -> Vec<String> {
        let site = json!({"data": [{"visitors": "900", "views": "1500", "depth_views": "700",
            "reached_25": "5", "reached_50": "4", "reached_75": "3", "reached_100": "2",
            "engaged_n": "9", "engaged_ms": "1234", "sample": "2", "t_ref": "1400"}]})
        .to_string();
        let mut bodies = vec![site];
        bodies.extend(DIMS.iter().map(|d| answer(d.cap)));
        bodies.extend([SEARCH, SEARCH_ZERO, sql::FEED].map(|d| answer(d.cap)));
        bodies.push(paths_answer(500));
        bodies
    }

    /// Parse, rows and path to post mapping, with the lookups answered from maps.
    fn one_day(bodies: &[String]) -> Vec<DailyRow> {
        let mut it = bodies.iter();
        let site = client::parse(it.next().unwrap()).unwrap();
        let mut out = rows::site(site.first());
        for dim in DIMS.into_iter().chain([SEARCH, SEARCH_ZERO]) {
            let r = client::parse(it.next().unwrap()).unwrap();
            out.extend(rows::top(dim, &r, 5000));
        }
        out.extend(rows::feeds(&client::parse(it.next().unwrap()).unwrap()));
        let paths = client::parse(it.next().unwrap()).unwrap();
        let langs = Langs {
            default: "en",
            one_language: false,
            stored: &["en".to_owned(), "vi".to_owned()],
        };
        let cands: Vec<Candidates> = paths
            .iter()
            .map(|r| rows::candidates(col(r, "path"), &langs))
            .collect();
        let from = serde_json::to_string(&redirect_spellings(&cands)).unwrap();
        // The redirects table answers for every third path; the posts table for 300 slugs.
        let redirects: HashMap<String, String> = (0..500)
            .filter(|i| i % 3 == 2)
            .map(|i| (format!("/old-path-{i}"), format!("/post-number-{}", i - 2)))
            .collect();
        let pairs = post_pairs(&cands, &redirects, &langs);
        let pairs_json = serde_json::to_string(&pairs).unwrap();
        let posts: HashMap<(String, String), i64> = pairs
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 2 == 0)
            .map(|(i, p)| (p.clone(), i64::try_from(i).unwrap()))
            .collect();
        let post = |l: &str, s: &str| posts.get(&(l.to_owned(), s.to_owned())).copied();
        let redirect = |p: &str| redirects.get(p).map(String::as_str);
        let ids = rows::resolve(&cands, &langs, &post, &redirect);
        out.extend(rows::posts(&paths, &ids));
        std::hint::black_box((&from, &pairs_json));
        out
    }

    #[test]
    fn stats_perf_rollup_one_day() {
        let bodies = bodies();
        assert!(one_day(&bodies).len() > 100);
        let best = (0..50)
            .map(|_| {
                let t = std::time::Instant::now();
                std::hint::black_box(one_day(&bodies));
                t.elapsed()
            })
            .min()
            .unwrap();
        eprintln!("perf stats rollup, one day, worst case: {best:?} (budget 2.5ms natively)");
        if std::env::var_os("PLUMBLOG_PERF_STRICT").is_some() {
            assert!(
                best.as_micros() < 2_500,
                "rollup day took {best:?} natively"
            );
        }
    }

    /// A cold site read of 90 days: today's live answers parsed and cached as the read does,
    /// the last-5-minutes answer, then 90 stored `site` rows (and as many for the period
    /// before), the stored breakdown rows and post candidates merged with today's.
    fn cold_read(bodies: &[String]) -> usize {
        let packed = read::pack(&one_day(bodies));
        let live = read::unpack(&packed).unwrap();
        let five = client::parse(r#"{"data":[{"visitors":"12","sample":"1"}]}"#).unwrap();
        let stored_site: Vec<merge::Row> = (0..180)
            .map(|i| merge::Row {
                kind: "site".into(),
                key: String::new(),
                visitors: 300 + i,
                views: 500 + i,
                depth_views: 200,
                reached: [100, 80, 60, 40],
                median: Some(20_000 + i),
            })
            .collect();
        let refs: Vec<&merge::Row> = stored_site.iter().collect();
        let totals = merge::Totals::of(&refs[..90]);
        let before = merge::Totals::of(&refs[90..]);
        let kinds = [
            "channel",
            "ref",
            "country",
            "device",
            "browser",
            "os",
            "lang",
            "campaign",
            "medium",
            "source",
            "search",
            "search_zero",
            "feed",
        ];
        let stored_rows: Vec<(String, String, i64, i64)> = kinds
            .iter()
            .flat_map(|k| {
                (0..=20).map(move |i| ((*k).to_owned(), format!("key-{i}"), 900 - i, 400 - i))
            })
            .collect();
        let mut all: Vec<(&str, &str, i64, i64)> = stored_rows
            .iter()
            .map(|(k, key, v, u)| (k.as_str(), key.as_str(), *v, *u))
            .collect();
        all.extend(
            live.iter()
                .filter(|r| !matches!(r.kind.as_str(), "site" | "sampled" | "post"))
                .map(|r| (r.kind.as_str(), r.key.as_str(), r.views, r.visitors)),
        );
        let breakdowns = merge::buckets(all);
        let mut sums: Vec<(i64, merge::PostSum)> = (0..40)
            .map(|i| {
                (
                    i,
                    merge::PostSum {
                        views: 900 - i,
                        visitors: 400,
                        depth_views: 300,
                        reached_100: 50,
                    },
                )
            })
            .collect();
        sums.extend(live.iter().filter(|r| r.kind == "post").filter_map(|r| {
            Some((
                r.key.parse::<i64>().ok()?,
                merge::PostSum {
                    views: r.views,
                    visitors: r.visitors,
                    depth_views: r.depth_views,
                    reached_100: r.reached[3],
                },
            ))
        }));
        let top = merge::top_posts(sums);
        let titles: std::collections::BTreeMap<i64, String> = top
            .iter()
            .map(|(id, _)| (*id, format!("Post {id}")))
            .collect();
        let posts = merge::with_titles(top, &titles);
        std::hint::black_box((&totals, &before, &five));
        breakdowns.len() + posts.len() + live.len()
    }

    #[test]
    fn stats_perf_cold_site_read() {
        let bodies = bodies();
        assert!(cold_read(&bodies) > 100);
        let best = (0..50)
            .map(|_| {
                let t = std::time::Instant::now();
                std::hint::black_box(cold_read(&bodies));
                t.elapsed()
            })
            .min()
            .unwrap();
        eprintln!("perf stats cold site read, 90 days: {best:?} (budget 2.5ms natively)");
        if std::env::var_os("PLUMBLOG_PERF_STRICT").is_some() {
            assert!(best.as_micros() < 2_500, "cold read took {best:?} natively");
        }
    }
}
