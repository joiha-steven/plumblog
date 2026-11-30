//! The R2 markers `plugins/on/<id>` mirror each plugin's enabled state for Worker code that
//! never reads D1, such as the analytics hit endpoint (docs/ARCHITECTURE.md, Plugins). The
//! Worker's plugin route keeps them in step; `blog deploy` and `blog restore` reconcile them
//! from D1 both ways, so a restored database or a toggle that failed halfway is set right.

use plumblog_i18n::key;
use plumblog_model::PLUGIN_ON_PREFIX;
use serde_json::Value;

use crate::cloudflare::{ApiError, Call, Endpoint};
use crate::d1::Database;
use crate::deploy::Site;
use crate::setup::Run;

/// Deletes every `plugins/on/*` object whose plugin is not enabled in D1, then puts a marker
/// for every enabled one. Never fails the command: a failure is one plain line, and the next
/// deploy tries again. A missing marker only stops the plugin's D1-free code; a stray one is what this
/// removes.
pub(crate) fn reconcile(run: &mut Run, site: &Site, db: &Database) {
    if let Err(e) = sync(run, site, db) {
        let error = e.message(run.cx.text);
        run.line(key!("cli.deploy.markers_failed"), &[("error", error)]);
    }
}

fn sync(run: &Run, site: &Site, db: &Database) -> Result<(), ApiError> {
    let on: Vec<String> = db
        .rows("SELECT id FROM plugins WHERE enabled = 1 ORDER BY id", &[])?
        .iter()
        .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let object = |e: Endpoint, key: &str| {
        Call::new(e)
            .param("bucket_name", site.bucket.clone())
            .param("object_key", key.to_owned())
    };
    // Deletes first and every call tried: a stray "on" marker lets an off plugin act (the
    // stats endpoint counts), a missing one only keeps it idle, so no failed put may skip a
    // delete. The first error is what the command reports.
    let mut first: Option<ApiError> = None;
    let listed = run.client.call_all(
        &Call::new(Endpoint::R2ObjectList)
            .param("bucket_name", site.bucket.clone())
            .query("prefix", PLUGIN_ON_PREFIX),
        1000,
        None,
    );
    match listed {
        Ok(listed) => {
            for key in listed
                .iter()
                .filter_map(|o| o.get("key").and_then(Value::as_str))
            {
                let id = key.strip_prefix(PLUGIN_ON_PREFIX).unwrap_or_default();
                if !on.iter().any(|o| o == id)
                    && let Err(e) = run.client.call(&object(Endpoint::R2ObjectDelete, key))
                {
                    first.get_or_insert(e);
                }
            }
        }
        Err(e) => {
            first.get_or_insert(e);
        }
    }
    for id in &on {
        let key = format!("{PLUGIN_ON_PREFIX}{id}");
        if let Err(e) = run.client.put_object(
            &object(Endpoint::R2ObjectPut, &key).raw("application/octet-stream", Vec::new()),
        ) {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}
