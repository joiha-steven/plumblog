//! The reads and the reservation behind the site-language budget check
//! (`api::v1::lang_budget`): small reads (a few settings, the listing counters of the languages
//! involved, the write counters of the day), never the posts or listing rows the change would
//! rebuild. Each read reports D1's `rows_read`, so the caller can log what the check cost.

use plumblog_model::Result;
use serde_json::Value;

use super::{D1Store, Stmt, bound, map_error, storage, text};

/// Listing counters of one language (`listing_counts`, migration 0019).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LangCounters {
    /// Whether the language has its home row: the settings triggers build only languages
    /// without one and drop only languages with one.
    pub built: bool,
    /// `listing` rows: entries of the home row (one per translation group with a listed post).
    pub listed: i64,
    /// `listing` rows with a series (entries of the series rows).
    pub in_series: i64,
    /// `tag_listing` rows (entries of the tag rows).
    pub tag_rows: i64,
    /// Counter rows by kind.
    pub authors: i64,
    pub series: i64,
    pub tags: i64,
}

/// Today's write counters (`rate_counts`, migration 0018).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayUsage {
    /// `day_rows` of every caller counted today: the part of the day's D1 writes the Worker
    /// saw (the owner's own session, reader comments, cron and sign-in are not in it).
    pub spent: i64,
    /// The caller's own `day_rows` today; `None` when its row is not on today (its count
    /// failed, or it never wrote).
    pub caller: Option<i64>,
}

impl D1Store {
    /// 1 query: `value_json` of `keys` that exist.
    pub(crate) async fn budget_settings(
        &self,
        keys: &[&str],
    ) -> Result<(Vec<(String, String)>, u64)> {
        let list = Value::from(keys.to_vec()).to_string();
        let s = self.stmt(
            "lang_budget_settings",
            "SELECT key AS c0, value_json AS c1 FROM settings \
             WHERE key IN (SELECT value FROM json_each(?1))",
            &[text(&list)],
        )?;
        let (rows, read) = self.read_counted(s).await?;
        let pairs = rows
            .iter()
            .filter_map(|r| Some((str_at(r, 0)?, str_at(r, 1)?)))
            .collect();
        Ok((pairs, read))
    }

    /// 1 query: the listing counters of `langs`, by primary key range (kind, lang), so it reads
    /// one row per counter of those languages (tags, authors and series in use), whatever the
    /// number of posts.
    pub(crate) async fn lang_counters(
        &self,
        langs: &[String],
    ) -> Result<(Vec<(String, LangCounters)>, u64)> {
        let list = Value::from(langs.to_vec()).to_string();
        let s = self.stmt(
            "lang_budget_counters",
            "SELECT lang AS c0, SUM(kind = 'home') AS c1, \
               SUM(CASE WHEN kind = 'home' THEN entries ELSE 0 END) AS c2, \
               SUM(CASE WHEN kind = 'series' THEN entries ELSE 0 END) AS c3, \
               SUM(CASE WHEN kind = 'tag' THEN entries ELSE 0 END) AS c4, \
               SUM(kind = 'author') AS c5, SUM(kind = 'series') AS c6, SUM(kind = 'tag') AS c7 \
             FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag') \
               AND lang IN (SELECT value FROM json_each(?1)) GROUP BY lang",
            &[text(&list)],
        )?;
        let (rows, read) = self.read_counted(s).await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let lang = str_at(r, 0).ok_or_else(|| storage("lang_budget_counters", "no lang"))?;
            let n = |i: usize| int_at(r, i);
            out.push((
                lang,
                LangCounters {
                    built: n(1) > 0,
                    listed: n(2),
                    in_series: n(3),
                    tag_rows: n(4),
                    authors: n(5),
                    series: n(6),
                    tags: n(7),
                },
            ));
        }
        Ok((out, read))
    }

    /// 1 query: what the write counters hold for UTC day `day` (every caller, and `key`'s).
    pub(crate) async fn day_usage(&self, key: &str, day: i64) -> Result<(DayUsage, u64)> {
        let s = self.stmt(
            "lang_budget_usage",
            "SELECT (SELECT COALESCE(SUM(day_rows), 0) FROM rate_counts WHERE day = ?1) AS c0, \
               (SELECT day_rows FROM rate_counts WHERE key = ?2 AND day = ?1) AS c1",
            &[bound(day), text(key)],
        )?;
        let (rows, read) = self.read_counted(s).await?;
        let r = rows
            .first()
            .ok_or_else(|| storage("lang_budget_usage", "no row"))?;
        let usage = DayUsage {
            spent: int_at(r, 0),
            caller: at(r, 1).map(|_| int_at(r, 1)),
        };
        Ok((usage, read))
    }

    /// 1 statement, atomic: adds `rows` to `key`'s day `day` only while that stays within `cap`,
    /// so two language changes at once cannot both pass on the same rows left. False when it
    /// would not fit (or the row is not on that day); writes nothing then.
    pub(crate) async fn reserve_day_rows(
        &self,
        key: &str,
        day: i64,
        rows: i64,
        cap: i64,
    ) -> Result<bool> {
        let s = self.stmt(
            "lang_budget_reserve",
            "UPDATE rate_counts SET day_rows = day_rows + ?3 \
             WHERE key = ?1 AND day = ?2 AND day_rows + ?3 <= ?4",
            &[text(key), bound(day), bound(rows), bound(cap)],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("lang_budget_reserve", &r)? > 0)
    }

    /// A read through `all()`, whose meta carries `rows_read` (`raw()` drops it). Rows come back
    /// as objects; every query here names its columns `c0`..`c9`, so their sorted keys (the
    /// map is ordered by key) are the SELECT order.
    async fn read_counted(&self, s: Stmt) -> Result<(Vec<Vec<Value>>, u64)> {
        self.faked(s.name, false)?;
        crate::subrequests::count();
        let r = s.inner.all().await.map_err(|e| map_error(s.name, &e))?;
        let read = r
            .meta()
            .ok()
            .flatten()
            .and_then(|m| m.rows_read)
            .unwrap_or_default() as u64;
        let rows = r
            .results::<serde_json::Map<String, Value>>()
            .map_err(|e| storage(s.name, &format!("{e:?}")))?;
        Ok((
            rows.into_iter()
                .map(|o| o.into_iter().map(|(_, v)| v).collect())
                .collect(),
            read,
        ))
    }
}

fn at(r: &[Value], i: usize) -> Option<&Value> {
    r.get(i).filter(|v| !v.is_null())
}

fn str_at(r: &[Value], i: usize) -> Option<String> {
    at(r, i).and_then(Value::as_str).map(str::to_owned)
}

/// An integer column; D1 hands numbers over as JS numbers, which may arrive as floats.
#[expect(
    clippy::cast_possible_truncation,
    reason = "counts and day rows stay far below 2^53"
)]
fn int_at(r: &[Value], i: usize) -> i64 {
    at(r, i)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or_default()
}
