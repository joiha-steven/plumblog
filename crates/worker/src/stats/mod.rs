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
    let from: Vec<&str> = cands
        .iter()
        .flat_map(|c| c.redirects.iter().map(String::as_str))
        .collect();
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
    let mut pairs: Vec<(String, String)> =
        cands.iter().flat_map(|c| c.posts.iter().cloned()).collect();
    for to in redirects.values() {
        pairs.extend(rows::candidates(to, &langs).posts);
    }
    pairs.sort();
    pairs.dedup();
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
