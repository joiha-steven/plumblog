//! How an import step ended badly (shared by `blog restore` and `blog backup check`).

use crate::setup::{Failure, Run};
use crate::text::Code;
use plumblog_i18n::key;

/// `outcome` goes to the record; `detail` is what Cloudflare or the network said, without
/// the sentences that tell a restore's owner what to do next.
pub(crate) struct Stopped {
    pub(super) outcome: &'static str,
    pub(crate) failure: Failure,
    pub(crate) detail: Option<String>,
}

pub(super) fn stopped(outcome: &'static str, failure: Failure) -> Stopped {
    Stopped {
        outcome,
        failure,
        detail: None,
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
        detail: Some(detail),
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
        detail: Some(detail),
        ..stopped("import_failed", failure)
    }
}
