//! The system-log row for a pushed theme the typography engine never ran for.
//!
//! `blog theme push` runs the engine when it converts `theme.toml`; a theme pushed by an
//! older `blog` declares `[typography] engine` but carries no font rules, so it renders
//! without its fonts. The owner reads this in the admin's system log and pushes again.

use plumblog_model::RequestId;
use plumblog_syslog::{Event, EventKind};
use std::cell::RefCell;
use std::rc::Rc;
use worker::wasm_bindgen::JsValue;
use worker::{Context, Env};

/// One row per theme version, however many isolates see it: a single statement that inserts
/// only when no row of the kind has this detail, so two isolates cannot both write. Once
/// retention prunes the row, a theme still unfixed is logged again, which is the point.
const INSERT_ONCE: &str = "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) \
    SELECT ?1, ?2, ?3, NULL, NULL, ?4 \
    WHERE NOT EXISTS (SELECT 1 FROM system_log WHERE kind = ?3 AND detail = ?4)";

thread_local! {
    /// This request's context, kept by [`keep_ctx`], so the insert can finish after the answer.
    static CTX: RefCell<Option<Rc<Context>>> = const { RefCell::new(None) };
}

/// Keeps the request's `ctx` for [`engine_output_missing`].
pub(crate) fn keep_ctx(ctx: &Rc<Context>) {
    CTX.with(|c| *c.borrow_mut() = Some(Rc::clone(ctx)));
}

/// The row for the pushed theme `name` at `version`, told apart from its other pushes by `hash`
/// (a theme with no version still logs again after a fix and a re-break). Runs after the
/// answer (`wait_until`), so a cold isolate does not wait on D1; a failed write is only logged.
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
    match CTX.with(|c| c.borrow().clone()) {
        Some(ctx) => ctx.wait_until(write),
        None => worker::wasm_bindgen_futures::spawn_local(write),
    }
}
