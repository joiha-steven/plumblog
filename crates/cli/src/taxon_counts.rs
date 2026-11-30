//! Keeps `tag_counts` and `series_counts` (migration 0016) equal to a recount of listed posts
//! (status `published`, kind `post`) per tag or series and language. The migration's triggers
//! keep them right on every write; this heal, run by `blog` right after migrations on every
//! deploy, setup and restore, fixes drift the triggers cannot see: rows from a restored dump
//! that was edited by hand, or SQL run with the triggers dropped.
//!
//! Batched (one read per [`BATCH`] tags or series, by id, plus one write request when the
//! batch has rows to fix), idempotent (a second run reads and writes nothing), resumable (a run
//! that stops part way leaves the rest for the next run), and safe next to a live Worker: the
//! write recounts and writes in ONE statement (an upsert whose values are the recount, writing
//! only rows that differ), and D1 runs one statement at a time, so a Worker write lands wholly
//! before or after it and its trigger keeps the row right. The read before it only decides
//! whether to send it; no value read there is ever written.

use crate::cloudflare::ApiError;
use crate::d1::Database;
use serde_json::Value;

/// The migration that adds the counters; before it is recorded there is nothing to heal.
pub const MIGRATION: &str = "0016_taxon_counts.sql";

/// Tags (or series) per request: the recount of a batch reads their listed posts' links once.
pub const BATCH: usize = 500;

/// The triggers of migration 0016. Without any of them the counters drift on the next write,
/// so `blog` stops rather than deploy over a database that lost them (a hand-edited dump).
pub const TRIGGERS: [&str; 6] = [
    "post_tags_count_insert",
    "post_tags_count_delete",
    "post_tags_count_update",
    "posts_count_insert",
    "posts_count_update",
    "posts_count_delete",
];

/// Which counters a batch healed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tags,
    Series,
}

/// What one run (or one batch) did: tags or series checked, counter rows written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub checked: u64,
    pub written: u64,
}

/// Why a run stopped.
#[derive(Debug)]
pub enum Error {
    Api(ApiError),
    /// The named triggers are not in the database.
    MissingTriggers(Vec<String>),
}

impl From<ApiError> for Error {
    fn from(e: ApiError) -> Self {
        Self::Api(e)
    }
}

/// `(taxon table, counter table, counter id column, recount of listed posts per id and lang
/// for ids in `(?, hi]`)`.
fn shape(kind: Kind) -> (&'static str, &'static str, &'static str, &'static str) {
    match kind {
        Kind::Tags => (
            "tags",
            "tag_counts",
            "tag_id",
            "SELECT pt.tag_id, p.lang, COUNT(*) FROM post_tags pt \
             CROSS JOIN posts p ON p.id = pt.post_id \
             WHERE pt.tag_id > ? AND pt.tag_id <= (SELECT hi FROM b) \
             AND p.status = 'published' AND p.kind = 'post' GROUP BY pt.tag_id, p.lang",
        ),
        Kind::Series => (
            "series",
            "series_counts",
            "series_id",
            "SELECT p.series_id, p.lang, COUNT(*) FROM posts p INDEXED BY posts_series \
             WHERE p.series_id > ? AND p.series_id <= (SELECT hi FROM b) \
             AND p.status = 'published' AND p.kind = 'post' GROUP BY p.series_id, p.lang",
        ),
    }
}

/// The batch after `?`: its last id `hi` (the limit is a literal: D1's REST params bind as
/// text), and the recount `r` of its ids. Binds `?` twice.
fn batch_cte(kind: Kind) -> String {
    let (table, _, _, recount) = shape(kind);
    format!(
        "WITH k(id) AS (SELECT id FROM {table} WHERE id > ? ORDER BY id LIMIT {BATCH}), \
         b(hi) AS (SELECT MAX(id) FROM k), \
         r(id, lang, n) AS MATERIALIZED ({recount}) "
    )
}

/// How many ids the batch after `?` holds, the last one, and how many of its counter rows
/// differ from the recount (`stale`). A read; binds `?` three times.
fn read_sql(kind: Kind) -> String {
    let (_, counts, col, _) = shape(kind);
    format!(
        "{}SELECT (SELECT COUNT(*) FROM k) AS n, (SELECT hi FROM b) AS hi, \
         (SELECT COUNT(*) FROM r LEFT JOIN {counts} c ON c.{col} = r.id AND c.lang = r.lang \
           WHERE c.posts IS NOT r.n) + \
         (SELECT COUNT(*) FROM {counts} c \
           WHERE c.{col} > ? AND c.{col} <= (SELECT hi FROM b) AND c.posts <> 0 \
           AND NOT EXISTS (SELECT 1 FROM r WHERE r.id = c.{col} AND r.lang = c.lang)) AS stale",
        batch_cte(kind)
    )
}

/// The heal of the batch after `?` (bound three times): the recount `r` of its ids, plus a 0
/// for each stored row that has no listed post any more, upserted where the stored value
/// differs. One statement, so the recount and the stored value are read at the same instant.
fn heal_sql(kind: Kind) -> String {
    let (_, counts, col, _) = shape(kind);
    format!(
        "{}INSERT INTO {counts} ({col}, lang, posts) \
         SELECT id, lang, n FROM r WHERE true \
         UNION ALL SELECT c.{col}, c.lang, 0 FROM {counts} c \
           WHERE c.{col} > ? AND c.{col} <= (SELECT hi FROM b) AND c.posts <> 0 \
           AND NOT EXISTS (SELECT 1 FROM r WHERE r.id = c.{col} AND r.lang = c.lang) \
         ON CONFLICT ({col}, lang) DO UPDATE SET posts = excluded.posts \
           WHERE posts IS NOT excluded.posts",
        batch_cte(kind)
    )
}

/// Fails with [`Error::MissingTriggers`] unless every trigger of [`TRIGGERS`] exists. 1 read.
///
/// # Errors
/// An API error, or the missing trigger names.
pub fn check_triggers(db: &Database) -> Result<(), Error> {
    // By table, not by name: the names contain INSERT/UPDATE/DELETE, and a body holding them
    // looks like a write to anything that sorts requests by those words (the setup tests do).
    let rows = db.rows(
        "SELECT name FROM sqlite_master WHERE type = 'trigger' \
         AND tbl_name IN ('posts', 'post_tags')",
        &[],
    )?;
    let found: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.get("name").and_then(Value::as_str))
        .collect();
    let missing: Vec<String> = TRIGGERS
        .iter()
        .filter(|t| !found.contains(t))
        .map(|t| (*t).to_owned())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Error::MissingTriggers(missing))
    }
}

/// Checks the triggers, then heals every tag's counters and every series', [`BATCH`] at a time.
/// `on_batch` gets each batch's counts. Returns the totals.
///
/// # Errors
/// Missing triggers (nothing written), or the first API error; batches before it stay
/// written, and the next run carries on.
pub fn sync(db: &Database, mut on_batch: impl FnMut(Kind, Counts)) -> Result<Counts, Error> {
    check_triggers(db)?;
    let mut total = Counts::default();
    for kind in [Kind::Tags, Kind::Series] {
        let (table, ..) = shape(kind);
        let (read, heal) = (read_sql(kind), heal_sql(kind));
        // Ids only grow within a run, so no batch is healed twice and the loop always ends.
        let mut after = 0i64;
        loop {
            let a = after.to_string();
            let p: &[&str] = &[&a, &a, &a];
            let rows = db.rows(&read, p)?;
            let row = rows.first();
            let field = |k: &str| row.and_then(|r| r.get(k)).and_then(Value::as_i64);
            let (Some(n), Some(stale)) = (field("n"), field("stale")) else {
                return Err(crate::d1::malformed(format!("{table} batch read: {row:?}")).into());
            };
            if n == 0 {
                break;
            }
            after = field("hi").ok_or_else(|| {
                crate::d1::malformed(format!("{table} batch read without hi: {row:?}"))
            })?;
            let written = if stale == 0 {
                0
            } else {
                db.query(&heal, p)?
                    .iter()
                    .map(crate::d1::StatementResult::changes)
                    .sum()
            };
            let batch = Counts {
                checked: n.unsigned_abs(),
                written,
            };
            on_batch(kind, batch);
            total.checked += batch.checked;
            total.written += batch.written;
            if n.unsigned_abs() < BATCH as u64 {
                break;
            }
        }
    }
    Ok(total)
}
