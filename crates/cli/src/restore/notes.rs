//! What `blog restore` prints after the import (split out of `restore.rs`, which may not grow).

use crate::d1::Database;
use crate::setup::Run;
use plumblog_i18n::key;

/// The lines after the import: "finished", the undo command, `blog posts rerender` when this
/// renderer would store some of the backup's posts differently (they carry the HTML of the
/// release that made it; a site known to serve another release than this blog is compared
/// against the wrong renderer, so no hint), and last, after an allowed restore of another
/// site's backup, the command that puts this site's address back: the database carries that
/// site's id and address, so nothing that checks the folder's marks (tokens, deploy) works
/// until `blog setup --change-origin` runs.
pub(super) fn restored(
    run: &mut Run,
    db: &Database,
    (shown, undo): (String, String),
    other_site: bool,
) {
    run.line(key!("cli.restore.done"), &[("file", shown)]);
    run.line(key!("cli.restore.undo"), &[("command", undo)]);
    let serving = crate::rerender::serving_release(&run.state).map(str::to_owned);
    if serving.is_none_or(|r| r == crate::release::VERSION) {
        crate::rerender::hint(run, db);
    }
    if !other_site {
        return;
    }
    let domain = run
        .state
        .domain
        .as_ref()
        .map_or(String::new(), |d| format!(" --domain {d}"));
    run.line(
        key!("cli.restore.other_site_next"),
        &[("command", format!("blog setup --change-origin{domain}"))],
    );
}
