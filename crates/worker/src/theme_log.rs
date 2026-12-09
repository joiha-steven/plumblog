//! The system-log row for a pushed theme the typography engine never ran for.
//!
//! `blog theme push` runs the engine when it converts `theme.toml`; a theme pushed by an
//! older `blog` declares `[typography] engine` but carries no font rules, so it renders
//! without its fonts. The owner reads this in the admin's system log and pushes again.

use plumblog_model::RequestId;
use plumblog_syslog::{Event, EventKind};
use worker::Env;
use worker::wasm_bindgen::JsValue;

/// One row per theme version, however many isolates see it: a single statement that inserts
/// only when no row of the kind has this detail, so two isolates cannot both write. Once
/// retention prunes the row, a theme still unfixed is logged again, which is the point.
const INSERT_ONCE: &str = "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) \
    SELECT ?1, ?2, ?3, NULL, NULL, ?4 \
    WHERE NOT EXISTS (SELECT 1 FROM system_log WHERE kind = ?3 AND detail = ?4)";

/// The row for the pushed theme `name` at `version`. A failed write is only logged: the page
/// renders either way.
pub(crate) async fn engine_output_missing(env: &Env, name: &str, version: Option<&str>) {
    // No `name@version` subject: the log reads an `@` with a dot after it as an email.
    let subject = format!("{name} {}", version.unwrap_or("-"));
    let event = Event::new(
        EventKind::ThemeEngineOutputMissing,
        RequestId::unknown(),
        worker::Date::now().as_millis(),
    )
    .subject(&subject);
    crate::theme_runtime::log(&format!(
        "theme.engine_output_missing name={name}; pushed with an older blog, so it renders \
         without its fonts: push it again with a current blog"
    ));
    let write = async {
        let params = [
            crate::d1::ubound(event.at_ms()),
            JsValue::from_str(event.request_id().as_str()),
            JsValue::from_str(event.kind().as_str()),
            JsValue::from_str(&event.detail()),
        ];
        env.d1("DB")?
            .prepare(INSERT_ONCE)
            .bind(&params)?
            .run()
            .await
    };
    if let Err(e) = write.await {
        crate::theme_runtime::log(&format!("theme.engine_output_missing log failed: {e}"));
    }
}
