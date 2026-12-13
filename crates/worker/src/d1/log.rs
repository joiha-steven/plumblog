use plumblog_model::{ErrorCode, RequestId, Result, UserId};
use plumblog_store::{Counted, DayCap, LogEntry, LogQuery, LogStore, WriteSlot};
use plumblog_syslog::{Event, EventKind, LogSink};
use worker::wasm_bindgen::JsValue;
use worker::{console_error, console_log};

use super::log_sql::{Bind, select};
use super::{D1Store, Row, bound, opt_int, opt_text, probe_limit, storage, text, ubound, uint};

fn read_entry(r: &mut Row) -> Result<LogEntry> {
    let id = r.int()?;
    let at_ms = r.uint()?;
    let raw_request = r.text()?;
    let request_id = RequestId::parse(&raw_request)
        .ok_or_else(|| storage("query_log", &format!("bad request id {raw_request:?}")))?;
    let kind = r.code("event kind", EventKind::parse)?;
    let actor = r.opt_int()?.map(UserId);
    // An unknown code (a row from another version) must not fail the whole list: shown raw.
    let raw_error = r.opt_text()?;
    let error = raw_error.as_deref().and_then(ErrorCode::parse);
    let detail = r.text()?;
    let actor_name = r.opt_text()?;
    let mut event = Event::restore(at_ms, request_id, kind, actor, error, &detail);
    if let (None, Some(raw)) = (error, raw_error.as_deref()) {
        event = event.field("stored_error", raw);
    }
    Ok(LogEntry {
        id,
        event,
        actor_name,
    })
}

impl LogStore for D1Store {
    async fn append(&self, e: Event) -> Result<i64> {
        // A missing actor fails the FK: InvalidInput. A sign-in kind is inserted only while
        // anonymity mode is off, decided inside the insert so it costs no read.
        // A `plugin.log` stores its anonymous form while anonymity mode is on, decided the
        // same way.
        let anon = e.anonymous_detail();
        let detail_sql = if anon.is_some() {
            format!(
                "CASE WHEN {} THEN ? ELSE ? END",
                plumblog_store::anonymity::ON_SQL
            )
        } else {
            "?".to_owned()
        };
        let sql = if e.kind().is_sign_in() {
            format!(
                "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) \
                 SELECT ?, ?, ?, ?, ?, ? WHERE NOT {}",
                plumblog_store::anonymity::ON_SQL
            )
        } else {
            format!(
                "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) \
                 VALUES (?, ?, ?, ?, ?, {detail_sql})"
            )
        };
        let mut binds = vec![
            uint(e.at_ms())?,
            text(e.request_id().as_str()),
            text(e.kind().as_str()),
            opt_int(e.actor_id().map(|a| a.0))?,
            opt_text(e.error_code().map(ErrorCode::as_str)),
        ];
        if let Some(anon) = &anon {
            binds.push(text(anon));
        }
        binds.push(text(&e.detail()));
        let s = self.stmt("log_append", &sql, &binds)?;
        let r = self.exec(s).await?;
        if Self::changes("log_append", &r)? == 0 {
            return Ok(0);
        }
        Self::last_row_id("log_append", &r)
    }

    // 1 query (the actor's name is joined in).
    async fn query_log(&self, q: LogQuery<'_>) -> Result<Vec<LogEntry>> {
        let (sql, binds) = select(&q);
        let params: Vec<JsValue> = binds
            .iter()
            .map(|b| match b {
                Bind::Text(s) => text(s),
                Bind::Int(n) => bound(*n),
                Bind::Time(t) => ubound(*t),
                Bind::Limit(n) => probe_limit(*n),
            })
            .collect();
        let s = self.stmt("query_log", &sql, &params)?;
        self.rows(s).await?.iter_mut().map(read_entry).collect()
    }

    // 1 query. Oldest first, so a run cut short by `limit` leaves the newest rows and the
    // next run continues where this one stopped.
    async fn prune_log(&self, older_than_ms: u64, keep_max: u32, limit: u32) -> Result<u64> {
        let s = self.stmt(
            "prune_log",
            "DELETE FROM system_log WHERE id IN (SELECT id FROM system_log \
             WHERE at_ms < ?1 OR id NOT IN \
             (SELECT id FROM system_log ORDER BY at_ms DESC, id DESC LIMIT ?2) \
             ORDER BY at_ms, id LIMIT ?3)",
            &[
                ubound(older_than_ms),
                JsValue::from(keep_max),
                JsValue::from(limit),
            ],
        )?;
        let r = self.exec(s).await?;
        let deleted = Self::changes("prune_log", &r)?;
        // What the free plan's daily write budget sees: each row once per table and index.
        if let Ok(Some(meta)) = r.meta() {
            console_log!(
                "prune_log deleted={deleted} rows_written={}",
                meta.rows_written.unwrap_or_default()
            );
        }
        Ok(deleted)
    }

    // 1 batch: the sweep writes nothing while no old claim is left, the insert nothing for a
    // minute already claimed.
    async fn claim_log_minute(&self, key: &str, minute: i64) -> Result<bool> {
        let sweep = self.stmt(
            "claim_log_minute",
            "DELETE FROM log_claims WHERE minute < ?",
            &[bound(minute - 1)],
        )?;
        let claim = self.stmt(
            "claim_log_minute",
            "INSERT OR IGNORE INTO log_claims (key, minute) VALUES (?, ?)",
            &[text(key), bound(minute)],
        )?;
        let r = self.batch("claim_log_minute", vec![sweep, claim]).await?;
        let inserted = r
            .get(1)
            .ok_or_else(|| storage("claim_log_minute", "batch returned no insert result"))?;
        Ok(Self::changes("claim_log_minute", inserted)? > 0)
    }

    // 1 statement, atomic: two isolates counting at once cannot both take the last slot, nor
    // both the day's last reservation. On a refusal the WHERE (or, for a new key over the cap,
    // the SELECT's) leaves the table as it is, so it writes no row (the Free plan's daily write
    // budget is what it protects); a second, read-only query then says which limit refused.
    // The cap setting is read inside the statement, so it costs no query of its own. The
    // reservation is a constant from code, written into the SQL, so the cap's parameters keep
    // their numbers in `refused_by`.
    async fn count_write(&self, slot: &WriteSlot<'_>) -> Result<Counted> {
        if slot.minute_limit == 0 {
            return Ok(Counted::Minute);
        }
        let (cap, reserve, mut params) = match slot.day_cap {
            DayCap::None => ("NULL", 0, Vec::new()),
            DayCap::Setting(d) => (
                CAP_SQL,
                slot.reserve,
                vec![text(d.key), bound(d.min), bound(d.max), bound(d.default)],
            ),
        };
        let mut all = vec![
            text(slot.key),
            bound(slot.minute),
            JsValue::from(slot.minute_limit),
            bound(slot.day),
        ];
        all.append(&mut params);
        let s = self.stmt(
            "count_write",
            &format!(
                "INSERT INTO rate_counts (key, minute, n, day, day_rows) \
                 SELECT ?1, ?2, 1, ?4, {reserve} WHERE {cap} IS NULL OR {reserve} <= {cap} \
                 ON CONFLICT (key) DO UPDATE SET \
                 n = CASE WHEN excluded.minute > minute THEN 1 ELSE n + 1 END, \
                 minute = max(minute, excluded.minute), \
                 day_rows = (CASE WHEN excluded.day > day THEN 0 ELSE day_rows END) + {reserve}, \
                 day = max(day, excluded.day) \
                 WHERE (excluded.minute > minute OR n < ?3) AND ({cap} IS NULL OR \
                 (CASE WHEN excluded.day > day THEN 0 ELSE day_rows END) <= {cap} - {reserve})"
            ),
            &all,
        )?;
        let r = self.exec(s).await?;
        let counted = if Self::changes("count_write", &r)? > 0 {
            Counted::Allowed
        } else {
            // D1 refused: a failed read of which limit must not turn that into an allowed write
            // (the caller allows on an error). The minute's 60 s is the safe answer.
            self.refused_by(slot, reserve, all)
                .await
                .unwrap_or_else(|e| {
                    console_error!(
                        "count_write: {} refused, which limit unknown ({e}); answering the minute",
                        slot.key
                    );
                    Counted::Minute
                })
        };
        // Test builds: what the statement cost, for tools/worker-test/rate-limits.test.mjs.
        #[cfg(feature = "contract-tests")]
        if let Ok(Some(meta)) = r.meta() {
            console_log!(
                "rate_count {} minute={} day={} counted={counted:?} rows_read={} rows_written={}",
                slot.key,
                slot.minute,
                slot.day,
                meta.rows_read.unwrap_or_default(),
                meta.rows_written.unwrap_or_default()
            );
        }
        Ok(counted)
    }

    // 1 statement; nothing to add when the row moved to another day. `max` keeps the CHECK
    // (day_rows >= 0) when a write wrote less than it reserved on a row reset meanwhile.
    async fn add_day_rows(&self, key: &str, day: i64, rows: i64) -> Result<()> {
        let s = self.stmt(
            "add_day_rows",
            "UPDATE rate_counts SET day_rows = max(0, day_rows + ?3) WHERE key = ?1 AND day = ?2",
            &[text(key), bound(day), bound(rows)],
        )?;
        self.exec(s).await.map(drop)
    }
}

/// The day cap a `DayCap::Setting` names, as SQL over parameters ?5 (key), ?6 (min), ?7 (max)
/// and ?8 (default): the stored value when it is digits only and in range, else the default.
const CAP_SQL: &str = "(SELECT COALESCE((SELECT CAST(value_json AS INTEGER) FROM settings \
     WHERE key = ?5 AND value_json <> '' AND value_json NOT GLOB '*[^0-9]*' \
     AND CAST(value_json AS INTEGER) BETWEEN ?6 AND ?7), ?8))";

impl D1Store {
    /// Which limit refused `slot`, which reserved `reserve` rows. An uncapped caller can only be
    /// refused by the minute (no query). Otherwise 1 read of its day and the cap, `params` being
    /// `count_write`'s.
    async fn refused_by(
        &self,
        slot: &WriteSlot<'_>,
        reserve: i64,
        params: Vec<JsValue>,
    ) -> Result<Counted> {
        if slot.day_cap == DayCap::None {
            return Ok(Counted::Minute);
        }
        let s = self.stmt(
            "count_write_refused",
            &format!(
                "SELECT (SELECT day FROM rate_counts WHERE key = ?1), \
                 (SELECT day_rows FROM rate_counts WHERE key = ?1), {CAP_SQL}"
            ),
            &params,
        )?;
        let mut r = self
            .row(s)
            .await?
            .ok_or_else(|| storage("count_write_refused", "no row"))?;
        let day = r.opt_int()?;
        let day_rows = r.opt_int()?;
        let cap = r.int()?;
        Ok(refusal(slot.day, cap, reserve, day.zip(day_rows)))
    }
}

/// Which limit refused a capped write reserving `reserve` rows, from its stored
/// `(day, day_rows)` (none: no row, as for a new key over the cap) and the cap. The day only
/// when today's rows leave no room for the reservation; else the minute, also when another
/// write moved the row on meanwhile: a 60 s retry is the safe answer, a wrong day refusal
/// would hold the caller until midnight.
fn refusal(day: i64, cap: i64, reserve: i64, stored: Option<(i64, i64)>) -> Counted {
    let today = match stored {
        Some((at, rows)) if at >= day => rows,
        _ => 0,
    };
    if today.saturating_add(reserve) > cap {
        Counted::Day
    } else {
        Counted::Minute
    }
}

impl LogSink for D1Store {
    async fn store_event(&self, event: Event) -> Result<()> {
        self.append(event).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::refusal;
    use plumblog_store::Counted;

    #[test]
    fn a_refusal_is_the_day_only_when_today_is_full() {
        assert_eq!(refusal(10, 5, 1, Some((10, 5))), Counted::Day);
        assert_eq!(
            refusal(10, 5, 1, Some((11, 9))),
            Counted::Day,
            "a day stamped ahead"
        );
        assert_eq!(refusal(10, 0, 1, None), Counted::Day, "cap 0, no row yet");
        // The minute refused, then another write moved the row to a new minute (n = 1).
        assert_eq!(refusal(10, 5, 1, Some((10, 4))), Counted::Minute);
        assert_eq!(
            refusal(10, 5, 1, Some((9, 9))),
            Counted::Minute,
            "yesterday's rows"
        );
        assert_eq!(refusal(10, 5, 1, None), Counted::Minute);
        // A reservation of 40: the day once fewer than 40 rows are left.
        assert_eq!(refusal(10, 100, 40, Some((10, 61))), Counted::Day);
        assert_eq!(refusal(10, 100, 40, Some((10, 60))), Counted::Minute);
        assert_eq!(refusal(10, 39, 40, None), Counted::Day, "a cap under one");
    }
}
