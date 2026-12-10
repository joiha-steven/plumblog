//! `GET /api/v1/backup`: the weekly backup's status (docs/decisions/2026-12-10-weekly-backup.md).
//! The route table has already checked `plugin.manage`. The work is the lazy JS module `backup`
//! (`crates/worker/js/backup-api.mjs`; [`crate::lazy_js`]), next to the job it reports on, so the
//! stale rule and the state's shape live in one place and cost the wasm nothing.

use plumblog_model::{Error, ErrorCode, Result};
use worker::js_sys::Object;

use crate::api::{Ctx, Principal, Reply};
use crate::lazy_js;

/// Hands the module nothing from the request: it reads the state and the switch itself (one D1
/// query) and answers only the safe fields.
pub async fn status(ctx: &Ctx, p: &Principal) -> Result<Reply> {
    let out = lazy_js::call(&ctx.env, "backup", &Object::new(), None)
        .await
        .map_err(|e| Error::new(ErrorCode::Internal, format!("backup module: {e}")))?;
    lazy_js::answer(ctx, p, &out, 200, &[]).await
}

#[cfg(test)]
mod tests {
    /// The module reads the key the store hides, and the plugin the job runs for.
    #[test]
    fn the_module_reads_the_internal_key() {
        let state = include_str!("../../../js/backup-state.mjs");
        let key = plumblog_store::WEEKLY_BACKUP_KEY;
        assert!(state.contains(&format!("KEY = \"{key}\"")));
        assert!(plumblog_store::is_internal_setting(key));
        assert!(include_str!("../../../js/backup-api.mjs").contains("./backup-state.mjs"));
    }

    /// The job reads the owner's public key from the key the store hides from every client.
    #[test]
    fn the_backup_key_is_read_by_the_job_and_hidden() {
        let key = plumblog_store::BACKUP_RECIPIENT_KEY;
        let state = include_str!("../../../js/backup-state.mjs");
        assert!(state.contains(&format!("key = '{key}'")));
        assert!(plumblog_store::is_internal_setting(key));
        let shown = plumblog_store::public_settings(vec![(key.into(), "\"x\"".into())]);
        assert!(shown.is_empty());
        // Written once a year: it moves the content version (no trigger migration for it).
        assert!(plumblog_store::setting_moves_version(key));
    }
}
