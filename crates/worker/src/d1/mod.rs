//! The store traits over Cloudflare D1. Behaves exactly like `plumblog_store::memory`
//! (same error codes, ordering, version bumps); the shared contract suite proves it
//! (`/__contract` in test builds, tools/worker-test/contract.test.mjs).
//!
//! Rules every method here follows:
//! - Values are always bound parameters; SQL text is fixed or built from fixed fragments.
//! - A write that touches more than one row is one `batch` (D1 runs it as a transaction).
//! - A precondition that only a read can check is re-asserted inside the batch by a
//!   [`guard`]: if a concurrent request changed it, the whole batch fails and nothing is
//!   written.
//! - Each read method says in a comment how many queries it makes.

mod anonymity;
mod auth;
#[cfg(test)]
mod baseline;
// The file lives with the rest of the comment code (`comments/`); declared here so its private
// helpers (`super::`) resolve as before.
#[path = "../comments/d1.rs"]
mod comments;
mod folder_redirects;
mod generated_keys;
mod lang_guard;
mod list_arms;
mod log;
mod log_sql;
pub(crate) mod mail;
mod media;
mod media_upload;
mod package_heads;
pub(crate) use package_heads::INSTALLED_MAX;
mod plugin_results;
mod post_save;
mod posts;
mod reader;
mod reader_sql;
mod redirects;
mod row;
mod sections;
#[cfg(test)]
mod sections_tests;
#[cfg(feature = "contract-tests")]
pub mod selftest;
mod settings;
mod signin;
pub(crate) mod subscriptions;
#[cfg(test)]
mod subscriptions_plan_tests;
mod tag_order;
#[cfg(test)]
mod tag_order_tests;
mod taxonomy;
mod two_step;
#[cfg(test)]
mod upkeep_tests;
mod users;
#[cfg(test)]
mod version_rules;
#[cfg(test)]
mod version_rules_tests;
mod webhooks;

use plumblog_model::{Error, ErrorCode, Result, UserId};
use plumblog_store::{
    OWNER_RESET_EXPIRES_KEY, OWNER_RESET_HASH_KEY, OWNER_RESET_USER_KEY, Proof, setup_hash_json,
};
use worker::wasm_bindgen::JsValue;
use worker::{D1Database, D1PreparedStatement, D1Result};

pub(crate) use lang_guard::{ANY_KIND, DayUsage, LangCounters, SlugProbe, slug_clash_error};
pub(crate) use package_heads::ThemeRow;
pub(crate) use posts::DuePost;
pub(crate) use row::Row;
pub(crate) use webhooks::PostDelivery;

/// D1 allows at most this many bound parameters per statement.
const MAX_PARAMS: usize = 100;

/// Every store trait over one D1 binding.
pub struct D1Store {
    db: D1Database,
    /// Test builds only: `read` or `write` makes that kind of query fail with D1's documented
    /// daily-limit text (set per request by `api`, behind the same locks as `/__contract`).
    #[cfg(feature = "contract-tests")]
    pub(crate) fake_daily_limit: Option<&'static str>,
    /// Rows D1 reports written by every statement this store ran (its `meta.rows_written`),
    /// for the daily write budget (`api::v1`, `LogStore::add_day_rows`). One store serves one
    /// request, so this is the request's total.
    written: std::cell::Cell<u64>,
    /// D1 calls this store made: with the rest of a request's calls it must stay under the
    /// request's subrequest limit (`plugin_events::after` shares what is left between parts).
    calls: std::cell::Cell<u32>,
}

impl D1Store {
    #[must_use]
    pub fn new(db: D1Database) -> Self {
        Self {
            db,
            #[cfg(feature = "contract-tests")]
            fake_daily_limit: None,
            written: std::cell::Cell::new(0),
            calls: std::cell::Cell::new(0),
        }
    }

    /// The error a test build fakes for a read (`write` false) or a write, else `None`.
    #[cfg(feature = "contract-tests")]
    fn faked(&self, name: &str, write: bool) -> Result<()> {
        match self.fake_daily_limit {
            Some(w) if (w == "write") == write => Err(classify_now(
                name,
                &format!(
                    "D1_ERROR: Your account has exceeded D1's free tier daily row {w} limit. Upgrade to a paid plan or wait until tomorrow (midnight UTC) to continue."
                ),
            )),
            _ => Ok(()),
        }
    }

    #[cfg(not(feature = "contract-tests"))]
    #[allow(clippy::unused_self, clippy::unnecessary_wraps)]
    fn faked(&self, _name: &str, _write: bool) -> Result<()> {
        Ok(())
    }

    /// Rows written so far by this store's statements, as D1 counts them.
    #[must_use]
    pub fn rows_written(&self) -> u64 {
        self.written.get()
    }

    /// Adds a statement's `rows_written`. Test builds log each one, so a worker-test can hold
    /// the total to D1's own numbers: `d1.rows <name> written=<n>`.
    fn wrote(&self, name: &str, rows: u64) {
        self.written.set(self.written.get().saturating_add(rows));
        #[cfg(feature = "contract-tests")]
        if rows > 0 {
            worker::console_log!("d1.rows {name} written={rows}");
        }
        #[cfg(not(feature = "contract-tests"))]
        let _ = name;
    }

    /// Records the `rows_written` of results; a result without meta counts as none.
    fn wrote_results<'a>(&self, name: &str, results: impl IntoIterator<Item = &'a D1Result>) {
        let rows = results
            .into_iter()
            .filter_map(|r| r.meta().ok().flatten())
            .map(|m| m.rows_written.unwrap_or_default() as u64)
            .sum();
        self.wrote(name, rows);
    }
}

/// A statement with the name used in error details, so a log line says which one failed.
pub(crate) struct Stmt {
    name: &'static str,
    inner: D1PreparedStatement,
    /// Not a plain read (`SELECT`/`WITH`): [`D1Store::rows`] then reads D1's meta too.
    writes: bool,
}

/// Why a batch did not commit.
pub(crate) enum Failure {
    /// A [`guard`] found its condition false: something read before the batch changed.
    Guard,
    Error(Error),
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self::Error(e)
    }
}

/// The CHECK message SQLite gives when a guard fires (`site` has `CHECK (id = 1)`).
const GUARD_MESSAGE: &str = "CHECK constraint failed: id = 1";

impl D1Store {
    /// Prepares `sql` with `params` bound in order.
    pub(crate) fn stmt(&self, name: &'static str, sql: &str, params: &[JsValue]) -> Result<Stmt> {
        if params.len() > MAX_PARAMS {
            return Err(storage(
                name,
                &format!("{} parameters > {MAX_PARAMS}", params.len()),
            ));
        }
        let inner = self
            .db
            .prepare(sql)
            .bind(params)
            .map_err(|e| storage(name, &message(&e)))?;
        let head = sql.trim_start().get(..6).unwrap_or("").to_ascii_uppercase();
        let writes = !(head.starts_with("SELECT") || head.starts_with("WITH"));
        Ok(Stmt {
            name,
            inner,
            writes,
        })
    }

    /// One D1 call made: counted here and, in test builds, in `crate::subrequests`.
    pub(crate) fn called(&self) {
        self.calls.set(self.calls.get().saturating_add(1));
        crate::subrequests::count();
    }

    /// The D1 calls this store has made so far.
    pub(crate) fn calls(&self) -> u32 {
        self.calls.get()
    }

    /// Runs a read and returns its rows.
    pub(crate) async fn rows(&self, s: Stmt) -> Result<Vec<Row>> {
        self.faked(s.name, false)?;
        self.called();
        if s.writes {
            return self.returning(s).await;
        }
        let raw = s
            .inner
            .raw_js_value()
            .await
            .map_err(|e| map_error(s.name, &e))?;
        raw.into_iter().map(|r| Row::new(s.name, r)).collect()
    }

    /// A write that returns rows (`RETURNING`): through `all()`, whose result carries the meta
    /// `raw()` drops. Its rows are objects; their values in key order are the columns in
    /// order, as `raw()` gives them (no `RETURNING` here repeats a name or uses a number).
    async fn returning(&self, s: Stmt) -> Result<Vec<Row>> {
        use worker::js_sys::{Array, Object, Reflect};
        use worker::wasm_bindgen::JsCast;
        let promise = s
            .inner
            .inner()
            .all()
            .map_err(|e| storage(s.name, &format!("{e:?}")))?;
        let out = worker::wasm_bindgen_futures::JsFuture::from(promise)
            .await
            .map_err(|e| classify(s.name, &js_message(&e)))?;
        let rows = Reflect::get(&out, &JsValue::from_str("meta"))
            .ok()
            .and_then(|m| Reflect::get(&m, &JsValue::from_str("rows_written")).ok())
            .and_then(|v| v.as_f64())
            .unwrap_or_default();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a row count D1 reports as a JS number"
        )]
        self.wrote(s.name, rows as u64);
        let results = Reflect::get(&out, &JsValue::from_str("results"))
            .ok()
            .and_then(|r| r.dyn_into::<Array>().ok())
            .ok_or_else(|| storage(s.name, "D1 all() returned no results array"))?;
        results
            .iter()
            .map(|r| {
                let obj = r
                    .dyn_into::<Object>()
                    .map_err(|v| storage(s.name, &format!("row is not an object: {v:?}")))?;
                Row::new(s.name, Object::values(&obj).into())
            })
            .collect()
    }

    /// Runs a read expected to return at most one row.
    pub(crate) async fn row(&self, s: Stmt) -> Result<Option<Row>> {
        Ok(self.rows(s).await?.into_iter().next())
    }

    /// Runs one write statement.
    pub(crate) async fn exec(&self, s: Stmt) -> Result<D1Result> {
        self.faked(s.name, true)?;
        self.called();
        let r = s.inner.run().await.map_err(|e| map_error(s.name, &e))?;
        self.wrote_results(s.name, [&r]);
        Ok(r)
    }

    /// Runs statements as one transaction: all of them or none.
    pub(crate) async fn batch(
        &self,
        what: &'static str,
        stmts: Vec<Stmt>,
    ) -> Result<Vec<D1Result>> {
        self.batch_guarded(what, stmts).await.map_err(|f| match f {
            Failure::Error(e) => e,
            Failure::Guard => storage(what, "guard fired in a batch without a guard"),
        })
    }

    /// Like [`Self::batch`], but tells a fired [`guard`] apart from other errors.
    pub(crate) async fn batch_guarded(
        &self,
        what: &'static str,
        stmts: Vec<Stmt>,
    ) -> std::result::Result<Vec<D1Result>, Failure> {
        self.faked(what, true)?;
        self.called();
        let names: Vec<&str> = stmts.iter().map(|s| s.name).collect();
        let n = stmts.len();
        let results = self
            .db
            .batch(stmts.into_iter().map(|s| s.inner).collect())
            .await
            .map_err(|e| {
                let msg = message(&e);
                if msg.contains(GUARD_MESSAGE) {
                    Failure::Guard
                } else {
                    // D1 does not say which statement failed; name the batch and its parts.
                    Failure::Error(classify_now(
                        &format!("{what} [{}]", names.join(", ")),
                        &msg,
                    ))
                }
            })?;
        self.wrote_results(what, &results);
        if results.len() != n {
            return Err(Failure::Error(storage(
                what,
                &format!(
                    "batch returned {} results for {n} statements",
                    results.len()
                ),
            )));
        }
        #[cfg(feature = "contract-tests")]
        log_rows_written(what, &names, &results);
        Ok(results)
    }

    /// Rows changed by a write result.
    pub(crate) fn changes(name: &'static str, r: &D1Result) -> Result<u64> {
        let meta = Self::meta(name, r)?;
        meta.changes
            .and_then(|c| u64::try_from(c).ok())
            .ok_or_else(|| storage(name, "D1 result has no change count"))
    }

    /// Row id of the row an INSERT added.
    pub(crate) fn last_row_id(name: &'static str, r: &D1Result) -> Result<i64> {
        let meta = Self::meta(name, r)?;
        meta.last_row_id
            .ok_or_else(|| storage(name, "D1 result has no last row id"))
    }

    fn meta(name: &'static str, r: &D1Result) -> Result<worker::D1ResultMeta> {
        r.meta()
            .map_err(|e| storage(name, &message(&e)))?
            .ok_or_else(|| storage(name, "D1 result has no meta"))
    }

    /// Rows returned by one statement of a batch (e.g. `RETURNING`), as `(column, i64)` maps.
    pub(crate) fn batch_ints(
        name: &'static str,
        r: &D1Result,
    ) -> Result<Vec<std::collections::HashMap<String, i64>>> {
        r.results().map_err(|e| storage(name, &message(&e)))
    }
}

/// A batch statement that aborts the whole batch unless `condition` (an SQL boolean over
/// `params`) holds. It tries to set `site.id` to 0, which `CHECK (id = 1)` rejects.
pub(crate) fn guard(
    store: &D1Store,
    name: &'static str,
    condition: &str,
    params: &[JsValue],
) -> Result<Stmt> {
    store.stmt(
        name,
        &format!("UPDATE site SET id = 0 WHERE id = 1 AND NOT ({condition})"),
        params,
    )
}

/// The SQL condition that `proof` still holds for `user` at `now`, and its parameters.
pub(crate) fn proof_condition(
    user: UserId,
    proof: &Proof,
    now: i64,
) -> Result<(&'static str, Vec<JsValue>)> {
    Ok(match proof {
        Proof::Session(h) => (
            "EXISTS (SELECT 1 FROM sessions WHERE token_hash = ? AND user_id = ?)",
            vec![text(h), bound(user.0)],
        ),
        Proof::Password(h) => (
            "EXISTS (SELECT 1 FROM users WHERE id = ? AND password_hash = ?)",
            vec![bound(user.0), text(h)],
        ),
        Proof::Passkey(id) => (
            "EXISTS (SELECT 1 FROM passkeys WHERE id = ? AND user_id = ?)",
            vec![bound(*id), bound(user.0)],
        ),
        // Both values exactly JSON integers, as `take_owner_reset` reads them.
        Proof::ResetCode(h) => (
            "EXISTS (SELECT 1 FROM settings h, settings u, settings e \
             WHERE h.key = ? AND h.value_json = ? AND u.key = ? AND u.value_json = ? \
             AND e.key = ? AND CAST(CAST(e.value_json AS INTEGER) AS TEXT) = e.value_json \
             AND CAST(e.value_json AS INTEGER) > ?)",
            vec![
                text(OWNER_RESET_HASH_KEY),
                text(&setup_hash_json(h)),
                text(OWNER_RESET_USER_KEY),
                text(&user.0.to_string()),
                text(OWNER_RESET_EXPIRES_KEY),
                int(now)?,
            ],
        ),
        #[cfg(feature = "contract-tests")]
        Proof::Unchecked => ("1", Vec::new()),
    })
}

/// A [`guard`] that aborts its batch unless `proof` holds for `user` at `now`.
pub(crate) fn proof_guard(store: &D1Store, user: UserId, proof: &Proof, now: i64) -> Result<Stmt> {
    let (condition, params) = proof_condition(user, proof, now)?;
    guard(store, "proof_guard", condition, &params)
}

/// What a write gives when the credential its request authenticated with is gone.
pub(crate) fn proof_gone() -> Error {
    Error::new(
        ErrorCode::Unauthenticated,
        "the credential this request authenticated with is gone",
    )
}

impl D1Store {
    /// Whether `proof` holds for `user` at `now` (to name why a guarded batch was refused).
    pub(crate) async fn proof_holds(&self, user: UserId, proof: &Proof, now: i64) -> Result<bool> {
        let (condition, params) = proof_condition(user, proof, now)?;
        let s = self.stmt(
            "proof_holds",
            &format!("SELECT ({condition}) AS ok"),
            &params,
        )?;
        Ok(self.row(s).await?.map(|mut r| r.int()).transpose()? == Some(1))
    }

    /// Inserts with `insert` (one row) only if `proof` holds, in one batch; the new row id.
    pub(crate) async fn insert_proven(
        &self,
        what: &'static str,
        user: UserId,
        proof: &Proof,
        now: i64,
        insert: Stmt,
    ) -> Result<i64> {
        let g = proof_guard(self, user, proof, now)?;
        match self.batch_guarded(what, vec![g, insert]).await {
            Ok(r) => Self::last_row_id(what, &r[1]),
            Err(Failure::Guard) => Err(proof_gone()),
            Err(Failure::Error(e)) => Err(e),
        }
    }
}

/// Test builds only: logs `d1.batch <what> statements=N rows_written=M parts=a:1,b:2 rows_read=R`,
/// M summed over the batch's `meta.rows_written`, `parts` the same per statement (in order) and
/// R the summed `meta.rows_read`, so a worker-test can hold a batch to its D1 budgets.
#[cfg(feature = "contract-tests")]
fn log_rows_written(what: &str, names: &[&str], results: &[D1Result]) {
    let each: Vec<usize> = results
        .iter()
        .map(|r| {
            r.meta()
                .ok()
                .flatten()
                .and_then(|m| m.rows_written)
                .unwrap_or(0)
        })
        .collect();
    let parts: Vec<String> = names
        .iter()
        .zip(&each)
        .map(|(n, c)| format!("{n}:{c}"))
        .collect();
    // The slug guards (`slug_free`, `slugs_free`) are part of `rows_read` (the language budget
    // estimates them); `guard_rows_read` is their share.
    let reads = |only_guards: bool| -> usize {
        names
            .iter()
            .zip(results)
            .filter(|(n, _)| !only_guards || n.starts_with("slug"))
            .filter_map(|(_, r)| r.meta().ok().flatten().and_then(|m| m.rows_read))
            .sum()
    };
    let (read, guard_read) = (reads(false), reads(true));
    worker::console_log!(
        "d1.batch {what} statements={} rows_written={} parts={} rows_read={read} guard_rows_read={guard_read}",
        results.len(),
        each.iter().sum::<usize>(),
        parts.join(",")
    );
}

/// Everything D1 says about an error: its message and, for D1 errors, the SQLite cause.
fn message(e: &worker::Error) -> String {
    match e {
        worker::Error::D1(d) => {
            let js: &worker::js_sys::Error = d.as_ref();
            format!("{} ({})", String::from(js.message()), d.cause())
        }
        other => other.to_string(),
    }
}

/// [`message`] for an error thrown by a D1 call made straight on the JS object.
fn js_message(e: &JsValue) -> String {
    use worker::wasm_bindgen::JsCast;
    let Some(err) = e.dyn_ref::<worker::js_sys::Error>() else {
        return format!("{e:?}");
    };
    let cause = worker::js_sys::Reflect::get(err, &JsValue::from_str("cause"))
        .ok()
        .filter(|c| !c.is_undefined())
        .map(|c| {
            c.dyn_ref::<worker::js_sys::Error>()
                .map_or_else(|| format!("{c:?}"), |c| String::from(c.message()))
        })
        .unwrap_or_default();
    format!("{} ({cause})", String::from(err.message()))
}

fn map_error(name: &str, e: &worker::Error) -> Error {
    classify_now(name, &message(e))
}

/// [`classify`] on the Worker's clock: a daily-limit error also says when the limit resets
/// (`resets_at`, ms), so every caller, MCP tools included, answers with it.
fn classify_now(name: &str, msg: &str) -> Error {
    let e = classify(name, msg);
    if e.code == ErrorCode::DailyLimit {
        let now = i64::try_from(worker::Date::now().as_millis()).unwrap_or(0);
        return e.with_number("resets_at", next_utc_midnight(now));
    }
    e
}

/// Which Free-plan daily row limit D1 says is used up (`read` or `write`), if it says so.
/// Cloudflare documents the text only, no numeric code, and not the prefix a Worker sees:
/// <https://developers.cloudflare.com/d1/observability/debug-d1/> (Error list, "List of
/// D1 errors": "Your account has exceeded D1's free tier daily row read limit. Upgrade to a
/// paid plan or wait until tomorrow (midnight UTC) ...", and the same for "write"); reset time:
/// <https://developers.cloudflare.com/d1/platform/pricing/> (Billing metrics, "Free daily usage
/// limits reset at 00:00 UTC"). So match the stable part (`free tier daily row read|write`, no apostrophe in it) anywhere, ignoring case. Never
/// observed for real: the `throwaway-site` drill captures it once.
fn daily_limit(msg: &str) -> Option<&'static str> {
    const STEM: &str = "free tier daily row ";
    let m = msg.to_lowercase();
    let rest = &m[m.find(STEM)? + STEM.len()..];
    ["read", "write"].into_iter().find(|w| rest.starts_with(w))
}

/// The next 00:00 UTC after `now` (ms): when the Free plan's daily limits start over.
pub(crate) fn next_utc_midnight(now: i64) -> i64 {
    const DAY_MS: i64 = 86_400_000;
    (now.div_euclid(DAY_MS) + 1).saturating_mul(DAY_MS)
}

/// Constraint errors are the caller's fault; anything else is a storage failure.
fn classify(name: &str, msg: &str) -> Error {
    if let Some(which) = daily_limit(msg) {
        // The system log is in D1 too, so it cannot record this while D1 refuses; the
        // request's error line in the Worker log (`api::log_error`) is the trace.
        return Error::new(
            ErrorCode::DailyLimit,
            format!("{name}: D1 daily row {which} limit used up: {msg}"),
        );
    }
    // Migration 0027 aborts a time zone write while anonymity mode is on with the code itself.
    let code = if msg.contains(ErrorCode::AnonymityOn.as_str()) {
        ErrorCode::AnonymityOn
    } else if msg.contains("UNIQUE constraint failed") {
        ErrorCode::Conflict
    } else if msg.contains("FOREIGN KEY constraint failed")
        || msg.contains("CHECK constraint failed")
    {
        ErrorCode::InvalidInput
    } else {
        ErrorCode::Storage
    };
    Error::new(code, format!("{name}: {msg}"))
}

pub(crate) fn storage(name: &str, msg: &str) -> Error {
    Error::new(ErrorCode::Storage, format!("{name}: {msg}"))
}

pub(crate) fn not_found(what: &str, id: impl std::fmt::Display) -> Error {
    Error::new(ErrorCode::NotFound, format!("{what} {id} not found"))
}

pub(crate) fn invalid(detail: impl Into<String>) -> Error {
    Error::new(ErrorCode::InvalidInput, detail)
}

/// Binds an integer. D1 takes JS numbers, exact only up to 2^53; larger is refused rather
/// than silently rounded.
pub(crate) fn int(n: i64) -> Result<JsValue> {
    worker::js_sys::Number::try_from(n)
        .map(JsValue::from)
        .map_err(|_| invalid(format!("integer {n} is too large to store")))
}

/// Binds an unsigned integer (log times).
pub(crate) fn uint(n: u64) -> Result<JsValue> {
    worker::js_sys::Number::try_from(n)
        .map(JsValue::from)
        .map_err(|_| invalid(format!("integer {n} is too large to store")))
}

/// Binds an integer that is only compared, never stored. Stored integers are within
/// +-(2^53 - 1) (see [`int`]), so clamping to +-2^53 (exact as f64) compares the same.
pub(crate) fn bound(n: i64) -> JsValue {
    const EDGE: f64 = 9_007_199_254_740_992.0;
    match int(n) {
        Ok(v) => v,
        Err(_) if n > 0 => JsValue::from_f64(EDGE),
        Err(_) => JsValue::from_f64(-EDGE),
    }
}

/// [`bound`] for unsigned values (log times).
pub(crate) fn ubound(n: u64) -> JsValue {
    uint(n).unwrap_or_else(|_| JsValue::from_f64(9_007_199_254_740_992.0))
}

pub(crate) fn opt_int(n: Option<i64>) -> Result<JsValue> {
    n.map_or(Ok(JsValue::NULL), int)
}

pub(crate) fn text(s: &str) -> JsValue {
    JsValue::from_str(s)
}

pub(crate) fn opt_text(s: Option<&str>) -> JsValue {
    s.map_or(JsValue::NULL, JsValue::from_str)
}

pub(crate) fn flag(b: bool) -> JsValue {
    JsValue::from_f64(if b { 1.0 } else { 0.0 })
}

/// `LIMIT` value: the page length capped at `MAX_PAGE`.
pub(crate) fn limit(n: u32) -> JsValue {
    JsValue::from(n.min(plumblog_store::MAX_PAGE))
}

/// `LIMIT` value for a list paged by a probe row (see `plumblog_store::probe_len`).
pub(crate) fn probe_limit(n: u32) -> JsValue {
    JsValue::from(n.min(plumblog_store::MAX_PAGE + 1))
}

/// How many times a read-then-write method retries when a guard fires: each retry re-reads,
/// so it either succeeds on fresh data or returns the error that data calls for.
pub(crate) const GUARD_RETRIES: usize = 3;

pub(crate) fn changed_concurrently(what: &str) -> Error {
    Error::new(
        ErrorCode::Conflict,
        format!("{what}: the row kept changing during the write; try again"),
    )
}

#[cfg(feature = "contract-tests")]
impl D1Store {
    /// Empties every table and resets the site row, so a contract case starts from a fresh
    /// migration. Children before parents so no foreign key blocks a delete.
    ///
    /// # Errors
    ///
    /// `Storage` if D1 refuses any statement; then nothing was deleted.
    pub async fn wipe(&self) -> Result<()> {
        const TABLES: &[&str] = &[
            "post_tags",
            "post_media",
            "revisions",
            "comments",
            "commenters",
            "posts_fts",
            "posts",
            "redirects",
            "redirect_prefixes",
            "generated_keys",
            "sessions",
            "passkeys",
            "api_tokens",
            "invites",
            "login_failures",
            "auth_challenges",
            "two_step_challenges",
            "two_step_recovery",
            "two_step",
            "media_upload_parts",
            "media_uploads",
            "media",
            "series",
            "tags",
            "settings",
            "extension_options",
            "plugins",
            "webhook_deliveries",
            "webhooks",
            "system_log",
            "users",
            "stats_daily",
            "upload_usage",
            "log_claims",
            "rate_counts",
        ];
        let mut stmts = Vec::with_capacity(TABLES.len() + 1);
        for t in TABLES {
            stmts.push(self.stmt("wipe", &format!("DELETE FROM {t}"), &[])?);
        }
        stmts.push(self.stmt(
            "wipe_site",
            "UPDATE site SET content_version = 1 WHERE id = 1",
            &[],
        )?);
        self.batch("wipe", stmts).await.map(drop)
    }
}

#[cfg(test)]
mod daily_limit_tests {
    use super::*;

    const READ: &str = "Your account has exceeded D1's free tier daily row read limit. Upgrade to a paid plan or wait until tomorrow (midnight UTC) to continue.";
    const WRITE: &str = "Your account has exceeded D1's free tier daily row write limit. Upgrade to a paid plan or wait until tomorrow (midnight UTC) to continue.";

    #[test]
    fn both_documented_texts_match_with_or_without_a_prefix_and_in_any_case() {
        for (text, which) in [(READ, "read"), (WRITE, "write")] {
            for msg in [
                text.to_owned(),
                format!("D1_ERROR: {text}"),
                format!("D1_ERROR: {text} (SQLITE_ERROR)"),
                text.replace('\'', "\u{2019}"),
                text.to_uppercase(),
                text.to_lowercase(),
            ] {
                assert_eq!(daily_limit(&msg), Some(which), "{msg}");
                let e = classify("posts.list", &msg);
                assert_eq!(e.code, ErrorCode::DailyLimit, "{msg}");
                assert!(e.detail.contains(which));
            }
        }
    }

    #[test]
    fn other_storage_errors_stay_store_failed() {
        for msg in [
            "D1_ERROR: no such table: posts",
            "D1 DB is overloaded",
            "Your account has exceeded D1's free tier daily row delete limit.",
            "exceeded D1's free tier daily row",
            "the free tier daily row count is high",
            "",
        ] {
            assert_eq!(classify("x", msg).code, ErrorCode::Storage, "{msg}");
        }
        assert_eq!(
            classify("x", "UNIQUE constraint failed: tags.slug").code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn next_midnight_is_the_next_00_00_utc() {
        const DAY: i64 = 86_400_000;
        assert_eq!(next_utc_midnight(0), DAY);
        assert_eq!(next_utc_midnight(DAY - 1), DAY);
        assert_eq!(next_utc_midnight(DAY), 2 * DAY);
        assert_eq!(next_utc_midnight(5 * DAY + 12_345), 6 * DAY);
    }
}
