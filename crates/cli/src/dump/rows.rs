//! Which rows a dump leaves out, and the page query's `WHERE`.

/// Tables whose rows a dump never carries. `sessions`: a restore ends every session anyway.
/// `login_failures`: the sign-in, passkey and search limiters, counters that mean nothing after a
/// restore, keyed by a hash of the caller's address; a backup must not hold what could trace the
/// site's users (docs/decisions/2026-12-05-backup-skips-sessions-and-limiters.md). `media_uploads`
/// and `media_upload_parts`: uploads in progress, each an R2 multipart upload that only the source
/// bucket has (docs/decisions/2026-12-07-chunked-upload.md). `generated_keys`: the Worker's keys.
/// `two_step_challenges`: a sign-in's five-minute code step, holding the password hash that
/// verified; dead after a restore (a session's reasoning). The secret (`two_step`) and recovery
/// codes travel, like passwords and passkeys: dropping them would turn two-step off unasked.
pub(crate) const NO_ROWS: &[&str] = &[
    "sessions",
    "login_failures",
    "media_uploads",
    "media_upload_parts",
    "generated_keys",
    "two_step_challenges",
];

/// Rows a dump leaves out of a table it otherwise carries, as `(table, condition kept)`. The
/// weekly backup job's state (`settings.weekly_backup`): restored, it would point the job at an
/// old run, whose finished parts it would write over (docs/decisions/2026-12-10-weekly-backup.md).
/// And the backup key (`settings.backup_recipient`): it belongs to the live site, so a copy never
/// swaps or removes it (restore/recipient.rs keeps the live one). The site's own copy
/// (crates/worker/js/backup-sql.mjs) skips the same rows.
const SKIP_ROWS: &[(&str, &str)] = &[(
    "settings",
    "key NOT IN ('weekly_backup', 'backup_recipient')",
)];

/// The `WHERE` of a page of `table` read after `cursor` (the last key read, as literals; `None`
/// for the first page), keyed by `keys`: empty when nothing is filtered.
pub(super) fn filter(table: &str, keys: &[String], cursor: Option<&[String]>) -> String {
    let after = cursor.map(|c| match c {
        [one] => format!("{} > {one}", keys[0]),
        _ => format!("({}) > ({})", keys.join(", "), c.join(", ")),
    });
    let conds: Vec<String> = SKIP_ROWS
        .iter()
        .filter(|(name, _)| *name == table)
        .map(|(_, cond)| (*cond).to_string())
        .chain(after)
        .collect();
    if conds.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conds.join(" AND "))
    }
}
