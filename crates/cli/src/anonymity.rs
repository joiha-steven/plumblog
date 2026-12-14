//! What `blog deploy` and `blog setup` do on Cloudflare while anonymity mode is on
//! (docs/decisions/2026-12-05-anonymity-mode.md): the Worker's logs off, and the plugin Worker's, and its workers.dev
//! address off once a custom domain serves the site. The Worker cannot change these about
//! itself, so the CLI does, on every deploy; each call is idempotent, so a re-run repairs a
//! failed one. Switching the mode off turns nothing back on.

use plumblog_i18n::key;
use plumblog_model::api::ANONYMITY_SETTING;
use serde_json::{Value, json};

use crate::cloudflare::{ApiError, Call, Endpoint};
use crate::d1::Database;
use crate::deploy::Site;
use crate::setup::{Failure, Run};
use crate::state::SiteState;
use crate::text::Code;

/// Whether the mode is on in D1: one primary-key read of the settings row. Anything but the
/// stored `true` is off, as in the Worker ([`plumblog_store::anonymity::is_on`]).
pub(crate) fn on(db: &Database) -> Result<bool, ApiError> {
    let rows = db.rows(
        "SELECT value_json FROM settings WHERE key = ?",
        &[ANONYMITY_SETTING],
    )?;
    Ok(plumblog_store::anonymity::is_on(
        rows.first()
            .and_then(|r| r.get("value_json"))
            .and_then(Value::as_str),
    ))
}

/// The site has a custom domain that has served a version: only then may workers.dev go, or
/// the site would answer nowhere.
pub(crate) fn domain_works(state: &SiteState) -> bool {
    state.domain.is_some() && state.domain_smoke_passed
}

/// The settings that keep no log: sent as the settings edit here and in the plugin Worker's
/// first upload ([`crate::deploy::jobs`]), so no request runs while logs are still on.
pub(crate) fn logs_off() -> Value {
    json!({
        "logpush": false,
        "observability": {
            "enabled": false,
            "logs": {"enabled": false, "invocation_logs": false},
            "traces": {"enabled": false}
        }
    })
}

/// Every step tried, each failure one line; any failure makes the command fail
/// ([`Code::AnonymityIncomplete`]) while the deploy itself stands.
pub(crate) fn enforce(run: &mut Run, site: &Site) -> Result<(), Failure> {
    let mut failed = false;
    // <https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/settings/methods/edit/>
    // The reference documents `observability.enabled` and `observability.logs.enabled` as separate
    // switches with no stated link, so logs (both of its required fields) and traces are sent off too.
    // The plugin Worker too: a part's `console` output would be kept for it otherwise. Setup
    // and deploy make it; one missing is skipped.
    let jobs = format!("{}{}", site.worker, crate::names::PLUGIN_WORKER_SUFFIX);
    for (script, done, may_be_absent) in [
        (
            site.worker.clone(),
            key!("cli.deploy.anonymity_logs_off"),
            false,
        ),
        (jobs, key!("cli.deploy.anonymity_jobs_logs_off"), true),
    ] {
        let logs = Call::new(Endpoint::ScriptSettingsEdit)
            .param("script_name", script)
            .json(logs_off());
        match run.client.call(&logs) {
            Ok(v) => {
                run.line(done, &[]);
                tail_warning(run, &v);
            }
            // No plugin Worker (a site set up before it existed): nothing to keep logs for.
            Err(e)
                if may_be_absent
                    && (e.status == Some(404) || e.has_code(crate::setup::SCRIPT_NOT_FOUND)) => {}
            Err(e) => failed |= step_failed(run, &e),
        }
    }
    let origin = site.origin.clone();
    if site.domain.is_none() {
        run.line(key!("cli.deploy.anonymity_no_domain"), &[]);
    } else if !domain_works(&run.state) {
        run.line(
            key!("cli.deploy.anonymity_domain_pending"),
            &[("origin", origin)],
        );
    } else {
        // Previews too: a preview URL is another workers.dev address of the same code.
        // <https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/subdomain/methods/create/>
        let off = Call::new(Endpoint::ScriptSubdomainSet)
            .param("script_name", site.worker.clone())
            .json(json!({"enabled": false, "previews_enabled": false}));
        match run.client.call(&off) {
            Ok(_) => run.line(
                key!("cli.deploy.anonymity_workers_dev_off"),
                &[("origin", origin)],
            ),
            Err(e) => failed |= step_failed(run, &e),
        }
    }
    if failed {
        return Err(Failure::new(
            Code::AnonymityIncomplete,
            run.cx.text,
            key!("cli.error.anonymity_incomplete"),
            &[],
        ));
    }
    Ok(())
}

/// Tail Workers still receive every log line; they are the owner's to keep or remove, so a
/// warning, read from the reply already in hand.
fn tail_warning(run: &mut Run, settings: &Value) {
    let names: Vec<String> = settings
        .get("tail_consumers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("service").and_then(Value::as_str))
        .map(crate::setup::printable)
        .collect();
    if !names.is_empty() {
        run.line(
            key!("cli.deploy.anonymity_tail_consumers"),
            &[("services", names.join(", "))],
        );
    }
}

fn step_failed(run: &mut Run, e: &ApiError) -> bool {
    let error = e.message(run.cx.text);
    run.line(
        key!("cli.deploy.anonymity_step_failed"),
        &[("error", error)],
    );
    true
}
