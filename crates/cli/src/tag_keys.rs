//! Fills `tags.sort_key` (migration 0015) for rows that have none: every tag from before the
//! migration, and any a Worker older than it wrote while a deploy was under way. SQL cannot
//! compute the key (Vietnamese collation), so `blog` computes it in Rust, the same function the
//! Worker uses, right after migrations are applied on every deploy, setup and restore.
//!
//! Batched (one read and one write request per [`BATCH`] rows), idempotent (only rows whose key
//! is `''` are read or written; a second run reads one empty index range and writes nothing),
//! resumable (a run that stops part way leaves the rest `''` for the next run), and safe next
//! to a live Worker: each write is guarded by `sort_key = ''`, so a key a newer Worker wrote
//! meanwhile is never overwritten.

use crate::cloudflare::ApiError;
use crate::d1::Database;
use plumblog_model::sort_key::tag_sort_key;
use serde_json::Value;

/// The migration that adds the column; before it is recorded there is nothing to fill.
pub const MIGRATION: &str = "0015_tag_sort_key.sql";

/// Rows per batch: one read and one write request each, well under D1's per-request limits.
pub const BATCH: usize = 500;

/// Rows without a key after an id, in id order, at most [`BATCH`]: a range of
/// `tags_sort_key` (`sort_key = '' AND id > ?`), so each batch reads only its own rows. The
/// limit is a literal: D1's REST params bind as text.
fn empty_sql() -> String {
    format!("SELECT id, name FROM tags WHERE sort_key = '' AND id > ? ORDER BY id LIMIT {BATCH}")
}
/// Writes a key only where none is stored yet.
const WRITE: &str = "UPDATE tags SET sort_key = ? WHERE id = ? AND sort_key = ''";

/// Fills every missing key, `BATCH` rows at a time. `on_batch` gets the rows each batch wrote.
/// Returns the total written.
///
/// # Errors
/// The first API error; batches before it stay written, and the next run carries on.
pub fn fill(db: &Database, mut on_batch: impl FnMut(u64)) -> Result<u64, ApiError> {
    let mut total = 0;
    // Ids only grow within a run, so even a row whose write did not take is never read twice
    // and the loop always ends.
    let mut after = 0i64;
    let empty = empty_sql();
    loop {
        let rows = db.rows(&empty, &[&after.to_string()])?;
        let mut keyed = Vec::with_capacity(rows.len());
        for r in &rows {
            let id = r.get("id").and_then(Value::as_i64);
            let name = r.get("name").and_then(Value::as_str);
            let (Some(id), Some(name)) = (id, name) else {
                return Err(crate::d1::malformed(format!(
                    "tags row without id or name: {r:?}"
                )));
            };
            keyed.push((id.to_string(), tag_sort_key(name)));
            after = after.max(id);
        }
        if keyed.is_empty() {
            return Ok(total);
        }
        let params: Vec<[&str; 2]> = keyed
            .iter()
            .map(|(id, key)| [key.as_str(), id.as_str()])
            .collect();
        let stmts: Vec<(&str, &[&str])> = params.iter().map(|p| (WRITE, &p[..])).collect();
        let written: u64 = db
            .batch(&stmts)?
            .iter()
            .map(crate::d1::StatementResult::changes)
            .sum();
        on_batch(written);
        total += written;
        if rows.len() < BATCH {
            return Ok(total);
        }
    }
}
