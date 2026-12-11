//! The backup key the site encrypts its copies for (`settings.backup_recipient`) belongs to the
//! live site, never to a copy (decision 2026-12-11-encrypted-backups). Dumps leave it out
//! (`dump::rows::SKIP_ROWS`), but one made before that holds it: restored, an older copy would
//! swap in a rotated-out key, and a plain one, dropping every table, would remove the key and
//! the next weekly copies would quietly stop being encrypted. So the import deletes whatever the
//! dump brought (counted by its reset log row, so the count check expects it gone) and puts the
//! live row back exactly as it was, or none when the site had none.

use super::reset::literal;
use crate::cloudflare::ApiError;
use crate::d1::Database;
use plumblog_store::BACKUP_RECIPIENT_KEY;
use serde_json::Value;

/// The settings keys the import's own reset removes: the credential ones plus the key's row.
pub(super) fn import_reset(mut keys: Vec<&'static str>) -> Vec<&'static str> {
    keys.push(BACKUP_RECIPIENT_KEY);
    keys
}

/// The live row put back after that reset, read just before the import (the restore holds the
/// site lock, which `blog backup key push` takes too, and nothing else writes it); empty when
/// the site has no key.
pub(super) fn keep_sql(db: &Database) -> Result<String, ApiError> {
    let rows = db.rows(
        "SELECT value_json, updated_at FROM settings WHERE key = ?",
        &[BACKUP_RECIPIENT_KEY],
    )?;
    let Some(row) = rows.first() else {
        return Ok(String::new());
    };
    let text = |k: &str| match row.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    Ok(format!(
        "\n-- plumblog restore: the live backup key\n\
         INSERT INTO settings (key, value_json, updated_at) VALUES ({}, {}, {});\n",
        literal(BACKUP_RECIPIENT_KEY),
        literal(&text("value_json")),
        literal(&text("updated_at")),
    ))
}
