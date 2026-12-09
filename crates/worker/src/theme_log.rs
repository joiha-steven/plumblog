//! The system-log row for a pushed theme the typography engine never ran for.
//!
//! `blog theme push` runs the engine when it converts `theme.toml`; a theme pushed by an
//! older `blog` declares `[typography] engine` but carries no font rules, so it renders
//! without its fonts. The owner reads this in the admin's system log and pushes again.

use plumblog_model::RequestId;
use plumblog_syslog::{Event, EventKind};
use std::cell::RefCell;
use worker::Env;
use worker::wasm_bindgen::JsValue;

/// One row per theme version, however many isolates see it: a single statement that inserts
/// only when no row of the kind has this detail, so two isolates cannot both write. Once
/// retention prunes the row, a theme still unfixed is logged again, which is the point.
const INSERT_ONCE: &str = "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) \
    SELECT ?1, ?2, ?3, NULL, NULL, ?4 \
    WHERE NOT EXISTS (SELECT 1 FROM system_log WHERE kind = ?3 AND detail = ?4)";

type Write = std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;

thread_local! {
    /// Writes waiting for a request or a cron run to finish: the code that finds a flagged theme
    /// has no `Context`, so it queues the write and the entry point that has one hands it over
    /// ([`take`]). Any live request may carry any queued write: the insert does not depend on whose it is.
    static PENDING: RefCell<Vec<Write>> = const { RefCell::new(Vec::new()) };
}

/// The queued writes, for the caller's `ctx.wait_until` (a request's or a cron run's).
pub(crate) fn take() -> Vec<Write> {
    PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// The row for the pushed theme `name` at `version`, told apart from its other pushes by `hash`
/// (a theme with no version still logs again after a fix and a re-break): the content hash of
/// the package, not the cache tag. Runs after the answer (the caller's `wait_until`, see
/// [`take`]), so a cold isolate does not wait on D1; a failed write is only logged.
pub(crate) fn engine_output_missing(env: &Env, name: &str, version: Option<&str>, hash: &str) {
    // No `name@version` subject: the log reads an `@` with a dot after it as an email.
    let subject = format!("{name} {}", version.unwrap_or("-"));
    let event = Event::new(
        EventKind::ThemeEngineOutputMissing,
        RequestId::unknown(),
        worker::Date::now().as_millis(),
    )
    .subject(&subject)
    .field("hash", hash);
    crate::theme_runtime::log(&format!(
        "theme.engine_output_missing name={name}; pushed with an older blog, so it renders \
         without its fonts: push it again with a current blog"
    ));
    let db = env.d1("DB");
    let write = async move {
        let params = [
            crate::d1::ubound(event.at_ms()),
            JsValue::from_str(event.request_id().as_str()),
            JsValue::from_str(event.kind().as_str()),
            JsValue::from_str(&event.detail()),
        ];
        let result = match db {
            Ok(db) => match db.prepare(INSERT_ONCE).bind(&params) {
                Ok(q) => q.run().await.map(|_| ()),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            crate::theme_runtime::log(&format!("theme.engine_output_missing log failed: {e}"));
        }
    };
    PENDING.with(|p| p.borrow_mut().push(Box::pin(write)));
}
