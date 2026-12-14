//! What `blog restore` prints after the import (split out of `restore.rs`, which may not grow).

use crate::d1::Database;
use crate::setup::{Run, printable};
use plumblog_i18n::key;
use serde_json::Value;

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
    two_step(run, db, other_site);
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

/// The command that lets `login` in without a two-step code.
fn off_command(login: &str) -> String {
    format!("blog admin two-step-off --login {login}")
}

/// Who has two-step on now that the recovery codes are gone, each with the way in when the
/// phone is lost too; after another site's backup, whom the import turned it off for
/// (`reset::OTHER_SITE_RESET`). Never silent: a failed read says so.
fn two_step(run: &mut Run, db: &Database, other_site: bool) {
    if other_site {
        match super::reset::two_step_off_logins(db, run.cx.now_ms) {
            Ok(logins) => {
                for login in logins.unwrap_or_default() {
                    let login = printable(&login);
                    run.line(key!("cli.restore.two_step_off"), &[("login", login)]);
                }
            }
            Err(e) => {
                let detail = printable(&e.message(run.cx.text));
                run.line(key!("cli.restore.two_step_off_all"), &[("detail", detail)]);
            }
        }
        return;
    }
    let sql = "SELECT u.login FROM two_step t JOIN users u ON u.id = t.user_id \
               WHERE t.enabled_at IS NOT NULL ORDER BY u.login";
    match db.rows(sql, &[]) {
        Ok(rows) => {
            for login in rows
                .iter()
                .filter_map(|r| r.get("login").and_then(Value::as_str))
            {
                let login = printable(login);
                let args = [("command", off_command(&login)), ("login", login)];
                run.line(key!("cli.restore.two_step_on"), &args);
            }
        }
        Err(e) => {
            let detail = printable(&e.message(run.cx.text));
            let args = [("detail", detail), ("command", off_command("<login>"))];
            run.line(key!("cli.restore.two_step_unknown"), &args);
        }
    }
}
