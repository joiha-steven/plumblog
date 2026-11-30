//! Decides `posts.excerpt_auto` (migration 0017) for rows that do not have it: rows from before
//! the migration, a restored backup from before it, and posts an older Worker created (one
//! serving after a rollback, or during a deploy that stopped after migrating). A row is
//! automatic (1) iff its stored excerpt equals the automatic excerpt of its stored Markdown,
//! computed by the renderer the Worker uses, else written (0). Runs right after migrations are
//! applied on every deploy, setup and restore.
//!
//! Batched (one read per [`BATCH`] undecided posts, plus one write request when a batch has rows),
//! idempotent (a decided row is never read again: the read walks the partial index of
//! undecided rows, so a run with nothing to do is one read of no row), resumable (a run that
//! stops part way leaves the rest undecided for the next run), and safe next to a live Worker:
//! each write is a compare-and-set on the version read and on the row still being undecided,
//! so an edit made meanwhile wins and the lost write is not an error. The version is not
//! bumped: the post's content does not change, so an open editor sees no conflict.

use crate::cloudflare::ApiError;
use crate::d1::Database;
use serde_json::Value;

/// The migration that adds the column; before it is recorded there is nothing to decide.
pub const MIGRATION: &str = "0017_post_excerpt_auto.sql";

/// Posts per batch. Each row carries its Markdown, so fewer than the tag sync's 500: a page of
/// long posts stays well under D1's per-request response size.
pub const BATCH: usize = 100;

/// Undecided posts after an id, in id order, at most [`BATCH`]: a range of the partial index
/// `posts_excerpt_auto_unknown`. The limit is a literal: D1's REST params bind as text.
fn read_sql() -> String {
    format!(
        "SELECT id, version, markdown, excerpt FROM posts \
         WHERE excerpt_auto IS NULL AND id > ? ORDER BY id LIMIT {BATCH}"
    )
}
/// Writes the decision only if the row is still the one read and still undecided.
const WRITE: &str =
    "UPDATE posts SET excerpt_auto = ? WHERE id = ? AND version = ? AND excerpt_auto IS NULL";

/// What one run (or one batch) did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub read: u64,
    pub written: u64,
}

/// True when `excerpt` is what the Worker computes for `markdown` (`excerpt: ""` on save).
#[must_use]
pub fn is_auto(markdown: &str, excerpt: &str) -> bool {
    plumblog_markdown::render(markdown, plumblog_markdown::Options::default()).excerpt == excerpt
}

/// Decides every undecided post, `BATCH` rows at a time. `on_batch` gets each batch's counts.
/// Returns the totals.
///
/// # Errors
/// The first API error; batches before it stay written, and the next run carries on.
pub fn sync(db: &Database, mut on_batch: impl FnMut(Counts)) -> Result<Counts, ApiError> {
    let mut total = Counts::default();
    let sql = read_sql();
    // Ids only grow within a run, so no row is read twice (a write lost to a race leaves the
    // row undecided, behind the cursor) and the loop always ends.
    let mut after = 0i64;
    loop {
        let rows = db.rows(&sql, &[&after.to_string()])?;
        // (decision, id, version read)
        let mut decided = Vec::with_capacity(rows.len());
        for r in &rows {
            let id = r.get("id").and_then(Value::as_i64);
            let version = r.get("version").and_then(Value::as_i64);
            let markdown = r.get("markdown").and_then(Value::as_str);
            let excerpt = r.get("excerpt").and_then(Value::as_str);
            let (Some(id), Some(version), Some(markdown), Some(excerpt)) =
                (id, version, markdown, excerpt)
            else {
                return Err(crate::d1::malformed(format!(
                    "posts row without id, version, markdown or excerpt (id {id:?})"
                )));
            };
            after = after.max(id);
            let auto = if is_auto(markdown, excerpt) { "1" } else { "0" };
            decided.push([auto.to_owned(), id.to_string(), version.to_string()]);
        }
        if rows.is_empty() {
            return Ok(total);
        }
        let stmts: Vec<(&str, Vec<&str>)> = decided
            .iter()
            .map(|p| (WRITE, p.iter().map(String::as_str).collect()))
            .collect();
        let stmts: Vec<(&str, &[&str])> = stmts.iter().map(|(s, p)| (*s, &p[..])).collect();
        let written = db
            .batch(&stmts)?
            .iter()
            .map(crate::d1::StatementResult::changes)
            .sum();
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
