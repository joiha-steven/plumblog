//! Keeps `tags.sort_key` (migration 0015) equal to the key of each tag's name. SQL cannot
//! compute the key (Vietnamese collation), so `blog` computes it in Rust, the same function the
//! Worker uses, right after migrations are applied on every deploy, setup and restore. It
//! fixes every row whose stored key is not the one its name gives: empty keys from before the
//! migration, and stale ones a Worker older than it left (one serving after a rollback, or
//! during a deploy that stopped after migrating, writes no key on create and keeps the old one
//! on rename).
//!
//! Batched (one read per [`BATCH`] tags, plus one write request when a batch has rows to fix),
//! idempotent (a second run reads every tag once and writes nothing), resumable (a run that
//! stops part way leaves the rest for the next run), and safe next to a live Worker: each write
//! is a compare-and-set on the key just read, so a key a Worker wrote meanwhile wins and the
//! lost write is not an error.

use crate::cloudflare::ApiError;
use crate::d1::Database;
use plumblog_model::sort_key::tag_sort_key;
use serde_json::Value;

/// The migration that adds the column; before it is recorded there is nothing to check.
pub const MIGRATION: &str = "0015_tag_sort_key.sql";

/// Rows per batch: one read and at most one write request each, well under D1's per-request
/// limits.
pub const BATCH: usize = 500;

/// Tags after an id, in id order, at most [`BATCH`]: a range of the primary key. The limit is a
/// literal: D1's REST params bind as text.
fn read_sql() -> String {
    format!("SELECT id, name, sort_key FROM tags WHERE id > ? ORDER BY id LIMIT {BATCH}")
}
/// Writes the key only if the row still holds the key that was read.
const WRITE: &str = "UPDATE tags SET sort_key = ? WHERE id = ? AND sort_key = ?";

/// What one run (or one batch) did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub read: u64,
    pub written: u64,
}

/// Checks every tag, `BATCH` rows at a time, and writes the keys that differ. `on_batch` gets
/// each batch's counts. Returns the totals.
///
/// # Errors
/// The first API error; batches before it stay written, and the next run carries on.
pub fn sync(db: &Database, mut on_batch: impl FnMut(Counts)) -> Result<Counts, ApiError> {
    let mut total = Counts::default();
    let sql = read_sql();
    // Ids only grow within a run, so no row is read twice and the loop always ends.
    let mut after = 0i64;
    loop {
        let rows = db.rows(&sql, &[&after.to_string()])?;
        // (new key, id, key read)
        let mut stale = Vec::new();
        for r in &rows {
            let id = r.get("id").and_then(Value::as_i64);
            let name = r.get("name").and_then(Value::as_str);
            let stored = r.get("sort_key").and_then(Value::as_str);
            let (Some(id), Some(name), Some(stored)) = (id, name, stored) else {
                return Err(crate::d1::malformed(format!(
                    "tags row without id, name or sort_key: {r:?}"
                )));
            };
            after = after.max(id);
            let key = tag_sort_key(name);
            if key != stored {
                stale.push([key, id.to_string(), stored.to_owned()]);
            }
        }
        if rows.is_empty() {
            return Ok(total);
        }
        let written = if stale.is_empty() {
            0
        } else {
            let stmts: Vec<(&str, Vec<&str>)> = stale
                .iter()
                .map(|p| (WRITE, p.iter().map(String::as_str).collect()))
                .collect();
            let stmts: Vec<(&str, &[&str])> = stmts.iter().map(|(s, p)| (*s, &p[..])).collect();
            db.batch(&stmts)?
                .iter()
                .map(crate::d1::StatementResult::changes)
                .sum()
        };
        let batch = Counts {
            read: rows.len() as u64,
            written,
        };
        on_batch(batch);
        total.read += batch.read;
        total.written += batch.written;
        if rows.len() < BATCH {
            return Ok(total);
        }
    }
}
