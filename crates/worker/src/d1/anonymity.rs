use plumblog_model::Result;
use plumblog_store::anonymity::{AnonymityStore, ON_SQL, Swept, ZONE_SETTING, log_cut_ms};
use plumblog_syslog::EventKind;
use worker::wasm_bindgen::JsValue;

use super::{D1Store, bump_if, text, ubound};

/// The sweep's log delete (binds: the 7-day cut in ms, the row limit), free of the runtime
/// so the plan test below can run it.
fn sweep_log_sql() -> String {
    let kinds = EventKind::SIGN_IN
        .iter()
        .map(|k| format!("'{}'", k.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "DELETE FROM system_log WHERE id IN (SELECT id FROM system_log \
         WHERE kind IN ({kinds}) OR at_ms < ?1 ORDER BY at_ms, id \
         LIMIT CASE WHEN {ON_SQL} THEN ?2 ELSE 0 END)"
    )
}

impl AnonymityStore for D1Store {
    // 1 batch. Every statement is gated on the mode, so a daily run while it is off changes
    // nothing and needs no read first.
    async fn anonymity_sweep(&self, now_ms: u64, limit: u32) -> Result<Swept> {
        let zone = [text(ZONE_SETTING)];
        let stmts = vec![
            bump_if(
                self,
                &format!("{ON_SQL} AND EXISTS (SELECT 1 FROM settings WHERE key = ?)"),
                &zone,
            )?,
            self.stmt(
                "anonymity_sweep_zone",
                &format!("DELETE FROM settings WHERE {ON_SQL} AND key = ?"),
                &zone,
            )?,
            self.stmt(
                "anonymity_sweep_tokens",
                &format!("DELETE FROM api_tokens WHERE {ON_SQL} AND revoked_at IS NOT NULL"),
                &[],
            )?,
            self.stmt(
                "anonymity_sweep_invites",
                &format!("DELETE FROM invites WHERE {ON_SQL} AND used_at IS NOT NULL"),
                &[],
            )?,
            self.stmt(
                "anonymity_sweep_passkeys",
                &format!(
                    "UPDATE passkeys SET name = '', last_used_at = NULL \
                     WHERE {ON_SQL} AND (name <> '' OR last_used_at IS NOT NULL)"
                ),
                &[],
            )?,
            // Oldest first through `system_log_at`, like retention, so a cut-short pass leaves
            // the newest rows for the next one. The gate is the LIMIT: 0 while the mode is off,
            // which SQLite checks before the walk. As a WHERE term it walked every row in some
            // SQLite versions (41k VM steps at 10k rows; the plan test below).
            self.stmt(
                "anonymity_sweep_log",
                &sweep_log_sql(),
                &[ubound(log_cut_ms(now_ms)), JsValue::from(limit)],
            )?,
        ];
        let results = self.batch("anonymity_sweep", stmts).await?;
        let log = results
            .last()
            .map_or(Ok(0), |r| Self::changes("anonymity_sweep_log", r))?;
        Ok(Swept { log })
    }
}

#[cfg(test)]
mod plans {
    use rusqlite::{Connection, StatementStatus};

    use super::sweep_log_sql;

    /// The log schema and `rows` entries, half of them sign-ins, all past the cut.
    fn db(rows: u32) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(include_str!("../../../../migrations/0001_init.sql"))
            .unwrap();
        c.execute_batch(&format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {rows}) \
             INSERT INTO system_log (at_ms, request_id, kind, detail) SELECT i, 'r', \
             CASE WHEN i % 2 = 0 THEN 'auth.sign_in' ELSE 'job.run' END, '' FROM n"
        ))
        .unwrap();
        c
    }

    /// VM steps and rows deleted of one sweep pass.
    fn pass(c: &Connection) -> (i32, usize) {
        let mut st = c.prepare(&sweep_log_sql()).unwrap();
        let n = st.execute((1_000_000_i64, 2_000_i64)).unwrap();
        (st.get_status(StatementStatus::VmStep), n)
    }

    /// While the mode is off the daily sweep must not walk the log: the gate is the LIMIT (0
    /// while off). As a WHERE term, inside or outside the subquery, this SQLite walked every
    /// row (red: 41,042 VM steps at 10k rows).
    #[test]
    fn the_sweep_skips_the_log_while_off_and_walks_it_by_time_while_on() {
        let c = db(10_000);
        let (steps, n) = pass(&c);
        assert_eq!(n, 0);
        assert!(steps < 200, "off walked the log: {steps} steps");
        c.execute_batch(
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', 0)",
        )
        .unwrap();
        let (_, n) = pass(&c);
        assert_eq!(n, 2_000, "one full pass");
        let plan: Vec<String> = c
            .prepare(&format!("EXPLAIN QUERY PLAN {}", sweep_log_sql()))
            .unwrap()
            .query_map((0_i64, 0_i64), |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.iter().any(|l| l.contains("USING INDEX system_log_at")),
            "oldest first through the time index: {plan:?}"
        );
    }
}
