//! How an import step ended badly (shared by `blog restore` and `blog backup check`).

use crate::setup::{Failure, Run};
use crate::text::Code;
use plumblog_i18n::key;

/// `outcome` goes to the record; `detail` is what Cloudflare or the network said, without
/// the sentences that tell a restore's owner what to do next.
pub(crate) struct Stopped {
    pub(super) outcome: &'static str,
    pub(crate) failure: Failure,
    pub(crate) detail: String,
}

pub(super) fn stopped(outcome: &'static str, failure: Failure) -> Stopped {
    // A plain API error reads the same to either command; the steps whose message carries a
    // restore's own advice set `detail` themselves.
    let detail = failure.message.clone();
    Stopped {
        outcome,
        failure,
        detail,
    }
}

fn fail(run: &Run, code: Code, k: plumblog_i18n::Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, run.cx.text, k, args)
}

/// The import may have run: the owner checks the site and has the undo command.
pub(super) fn uncertain(run: &Run, undo: &str, detail: String) -> Stopped {
    let failure = fail(
        run,
        Code::RestoreImportUncertain,
        key!("cli.error.restore_import_uncertain"),
        &[("detail", detail.clone()), ("undo", undo.to_string())],
    );
    Stopped {
        detail,
        ..stopped("import_uncertain", failure)
    }
}

/// Cloudflare said the import failed; D1 undoes a failed import.
pub(super) fn import_failed(run: &Run, undo: &str, detail: String) -> Stopped {
    let failure = fail(
        run,
        Code::RestoreImportFailed,
        key!("cli.error.restore_import_failed"),
        &[("detail", detail.clone()), ("undo", undo.to_string())],
    );
    Stopped {
        detail,
        ..stopped("import_failed", failure)
    }
}

/// The file never reached Cloudflare intact: nothing was imported.
pub(super) fn upload_failed(run: &Run, reason: String) -> Stopped {
    let failure = fail(
        run,
        Code::RestoreUploadFailed,
        key!("cli.error.restore_upload_failed"),
        &[("reason", reason.clone())],
    );
    Stopped {
        detail: reason,
        ..stopped("upload_failed", failure)
    }
}

/// The file arrived with another checksum than it was sent with.
pub(super) fn upload_mismatch(run: &Run, got: &str, want: &str) -> Stopped {
    let failure = fail(
        run,
        Code::RestoreUploadMismatch,
        key!("cli.error.restore_upload_mismatch"),
        &[("got", got.to_string()), ("want", want.to_string())],
    );
    Stopped {
        detail: format!("checksum {got}, expected {want}"),
        ..stopped("upload_failed", failure)
    }
}
