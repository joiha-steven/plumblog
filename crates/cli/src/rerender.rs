//! `blog posts rerender` (#491): posts are rendered when saved, so a renderer change reaches
//! old posts only at their next edit. This renders each post's stored Markdown here, with the
//! renderer the Worker uses (`plumblog_markdown::stored`, one copy for both), and writes only
//! the rows whose stored rendering differs: HTML, table of contents, word count, reading time,
//! and the excerpt when it is automatic. The search row follows when the visible text changed.
//!
//! The author changed nothing, so `version`, `updated_at`, revisions, feeds and webhooks stay
//! as they are. Each write is a compare-and-set on the version read: an edit made meanwhile
//! wins (it rendered the post itself). A post whose new HTML would use other media than the
//! stored one is left alone and named (its `post_media` rows follow the HTML on a save), so a
//! re-render never changes what a post holds against deletion.
//!
//! Batched like the excerpt backfill: one read per [`BATCH`] posts, one write request for a
//! batch with changes. A run cut short is finished by running it again: rows already done read
//! as unchanged and are not written twice.

use crate::cloudflare::{ApiError, Client};
use crate::d1::{self, Database};
use crate::deploy::{self, Lock};
use crate::setup::{Context, Failure, Run};
use crate::state::SiteState;
use crate::text::Code;
use crate::{admin, release};
use plumblog_i18n::key;
use plumblog_markdown::stored::{Stored, media_ids, plain_text, stored};
use plumblog_store::search::fold;
use serde_json::{Map, Value};
use std::io::Write;

/// Posts per read: each row carries its Markdown and HTML, so the response stays small.
pub const BATCH: usize = 100;

/// Every post after an id, in id order: the primary key, so a page costs its rows only.
fn read_sql() -> String {
    format!(
        "SELECT id, version, markdown, html, toc_json, word_count, reading_minutes, excerpt, \
         excerpt_auto FROM posts WHERE id > ? ORDER BY id LIMIT {BATCH}"
    )
}

/// The new rendering, only if the row is still the version read.
const WRITE: &str = "UPDATE posts SET html = ?, toc_json = ?, word_count = ?, \
     reading_minutes = ?, excerpt = ? WHERE id = ? AND version = ?";
/// The search row, as a save writes it (`crates/worker/src/d1/post_save.rs`): folded text.
const WRITE_SEARCH: &str = "UPDATE posts_fts SET body = ? WHERE rowid = ? \
     AND EXISTS (SELECT 1 FROM posts WHERE id = ? AND version = ?)";

/// What a run (or one batch) found and did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Posts read.
    pub read: u64,
    /// Posts whose stored rendering differs from this renderer's.
    pub changed: u64,
    /// Post rows written (an edit made meanwhile makes this less than `changed`).
    pub written: u64,
    /// Search rows written.
    pub search_written: u64,
    /// Posts left alone because their new HTML would use other media, ids ascending.
    pub media_changed: Vec<i64>,
    /// Database rows the writes cost (D1's `rows_written`: the search index writes several
    /// per post); in a dry run, the estimate of what they would cost.
    pub rows: u64,
    /// The run stopped before a batch that would have passed the day's budget; running it
    /// again (after D1's daily reset) carries on.
    pub stopped: bool,
}

/// Rows a search row write is guessed to cost until the run has measured its own: FTS5
/// rewrites its content, size and token index rows (26 a post measured on a copy of the demo,
/// 9 for a one-line post).
pub const SEARCH_ROWS_GUESS: u64 = 30;

/// The part of the plan's daily D1 writes one run may spend: half, so comments, saves and the
/// cron keep the other half the same day.
#[must_use]
pub fn day_budget(plan: plumblog_model::plan::Plan) -> u64 {
    u64::try_from(plan.limits().d1_daily_rows / 2).unwrap_or(0)
}

fn rows_written(r: &crate::d1::StatementResult) -> u64 {
    r.meta
        .get("rows_written")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| r.changes())
}

/// One post row as read.
struct Row<'a> {
    id: i64,
    version: i64,
    markdown: &'a str,
    html: &'a str,
    toc_json: &'a str,
    word_count: i64,
    reading_minutes: i64,
    excerpt: &'a str,
    /// `Some(true)`: automatic; `Some(false)`: written by hand; `None`: not decided yet (the
    /// excerpt backfill decides it on the next deploy), so it is left as it is.
    excerpt_auto: Option<bool>,
}

fn row(r: &Map<String, Value>) -> Option<Row<'_>> {
    let s = |k: &str| r.get(k).and_then(Value::as_str);
    let n = |k: &str| r.get(k).and_then(Value::as_i64);
    Some(Row {
        id: n("id")?,
        version: n("version")?,
        markdown: s("markdown")?,
        html: s("html")?,
        toc_json: s("toc_json")?,
        word_count: n("word_count")?,
        reading_minutes: n("reading_minutes")?,
        excerpt: s("excerpt")?,
        excerpt_auto: n("excerpt_auto").map(|v| v == 1),
    })
}

/// What changes for one row: `None` when this renderer stores the same.
fn change(r: &Row, new: &Stored) -> Option<String> {
    let excerpt = if r.excerpt_auto == Some(true) {
        new.excerpt.as_str()
    } else {
        r.excerpt
    };
    let same = new.html == r.html
        && new.toc_json == r.toc_json
        && new.word_count == r.word_count
        && new.reading_minutes == r.reading_minutes
        && excerpt == r.excerpt;
    (!same).then(|| excerpt.to_owned())
}

/// Re-renders every post, [`BATCH`] at a time; with `dry_run` reads and compares only.
/// Stops before a batch whose writes would take the run past `budget` rows. `on_batch` gets
/// each batch's counts. Returns the totals.
///
/// # Errors
/// The first API error, or a row without the columns read; batches before it stay written,
/// and the next run carries on.
pub fn run_batches(
    db: &Database,
    dry_run: bool,
    budget: u64,
    on_batch: impl FnMut(&Counts),
) -> Result<Counts, ApiError> {
    run_limited(db, dry_run, budget, u32::MAX, on_batch)
}

/// [`run_batches`] that stops after `max_batches` reads (the oldest posts first).
fn run_limited(
    db: &Database,
    dry_run: bool,
    budget: u64,
    max_batches: u32,
    mut on_batch: impl FnMut(&Counts),
) -> Result<Counts, ApiError> {
    let mut total = Counts::default();
    let mut batches = 0u32;
    let sql = read_sql();
    let mut after = 0i64;
    loop {
        let rows = db.rows(&sql, &[&after.to_string()])?;
        let mut batch = Counts {
            read: rows.len() as u64,
            ..Counts::default()
        };
        // (statement, params) for the batch's writes.
        let mut writes: Vec<(&str, Vec<String>)> = Vec::new();
        for r in &rows {
            let r = row(r).ok_or_else(|| {
                crate::d1::malformed(format!("posts row without the columns read: {r:?}"))
            })?;
            after = after.max(r.id);
            let new = stored(r.markdown);
            let Some(excerpt) = change(&r, &new) else {
                continue;
            };
            if media_ids(&new.html) != media_ids(r.html) {
                batch.media_changed.push(r.id);
                continue;
            }
            batch.changed += 1;
            let (id, version) = (r.id.to_string(), r.version.to_string());
            writes.push((
                WRITE,
                vec![
                    new.html.clone(),
                    new.toc_json.clone(),
                    new.word_count.to_string(),
                    new.reading_minutes.to_string(),
                    excerpt,
                    id.clone(),
                    version.clone(),
                ],
            ));
            if new.search_text != plain_text(r.html) {
                writes.push((
                    WRITE_SEARCH,
                    vec![fold(&new.search_text), id.clone(), id, version],
                ));
            }
        }
        let searches = (writes.len() as u64).saturating_sub(batch.changed);
        // Once rows were written, what they cost on average is the better guess.
        let per_search = if total.search_written > 0 {
            total
                .rows
                .saturating_sub(total.written)
                .div_ceil(total.search_written)
        } else {
            SEARCH_ROWS_GUESS
        };
        let guess = batch.changed + searches * per_search;
        if dry_run {
            batch.rows = guess;
        } else if total.rows + guess > budget {
            total.stopped = true;
            return Ok(total);
        }
        if !dry_run && !writes.is_empty() {
            let params: Vec<Vec<&str>> = writes
                .iter()
                .map(|(_, p)| p.iter().map(String::as_str).collect())
                .collect();
            let stmts: Vec<(&str, &[&str])> = writes
                .iter()
                .zip(&params)
                .map(|((s, _), p)| (*s, &p[..]))
                .collect();
            // One row each; a yes/no, since an FTS5 update reports its shadow-table rows too.
            for (res, (s, _)) in db.batch(&stmts)?.iter().zip(&writes) {
                batch.rows += rows_written(res);
                let done = u64::from(res.changes() > 0);
                if *s == WRITE {
                    batch.written += done;
                } else {
                    batch.search_written += done;
                }
            }
        }
        on_batch(&batch);
        total.read += batch.read;
        total.changed += batch.changed;
        total.written += batch.written;
        total.search_written += batch.search_written;
        total.rows += batch.rows;
        total.media_changed.extend(batch.media_changed);
        batches += 1;
        if rows.len() < BATCH || batches >= max_batches {
            return Ok(total);
        }
    }
}

/// Posts a hint reads: 5 requests of [`BATCH`], so a deploy of a big blog does not wait for
/// every post. A renderer change shows in the first few hundred posts, so a yes/no is enough.
pub const HINT_BATCHES: u32 = 5;

/// After a deploy or a restore: names `blog posts rerender` once when a sample of the saved
/// posts would be stored differently by this renderer (0.1.2 upgrade drill: an upgraded or
/// restored blog kept its old post HTML and nothing said so). Never fails the caller: if the
/// posts cannot be read, it says so and gives the command to run by hand. Reads only.
///
/// Why not heal by itself (decision 2026-12-11-rerender-hint): the Worker has 10 ms of CPU per
/// request on Free, a post's search row costs about 30 D1 rows written, and the owner's
/// 100,000 daily rows are shared with comments and saves.
pub(crate) fn hint(run: &mut Run, db: &Database) {
    match run_limited(db, true, 0, HINT_BATCHES, |_| {}) {
        Ok(c) if c.changed + c.media_changed.len() as u64 > 0 => run.line(
            key!("cli.rerender_hint.stale"),
            &[
                (
                    "count",
                    (c.changed + c.media_changed.len() as u64).to_string(),
                ),
                ("read", c.read.to_string()),
            ],
        ),
        Ok(_) => {}
        Err(e) => run.line(
            key!("cli.rerender_hint.check_failed"),
            &[("detail", e.message(run.cx.text))],
        ),
    }
}

/// The release whose renderer the site serves, as this folder recorded it: the last deploy
/// that switched the site, unless a code rollback came after it. `None` when unknown (a
/// record from before releases were recorded, or a rollback since).
#[must_use]
pub fn serving_release(st: &SiteState) -> Option<&str> {
    let last = st
        .deploys
        .iter()
        .rev()
        .find(|d| d.outcome.starts_with("deployed"))?;
    let rolled_back = st
        .rollbacks
        .iter()
        .any(|r| r.kind == "version" && r.at > last.at);
    if rolled_back {
        return None;
    }
    last.release.as_deref()
}

/// `blog posts rerender`: refuses unless the site serves this release's renderer (a post
/// rendered here must look as the Worker would render it now), then re-renders in batches,
/// one progress line each, and bumps the content version once if anything was written.
///
/// # Errors
/// [`Failure`] with a stable code: `rerender.release_mismatch` before anything is read.
pub fn command(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
    dry_run: bool,
) -> Result<Counts, Failure> {
    let _lock = Lock::take(cx)?;
    let (st, site) = deploy::start(client, account_id, cx)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    let db = Database::new(client, site.db_id.clone());
    admin::check_ours(&run, &site.worker, &db)?;
    let serving = serving_release(&run.state).map(str::to_owned);
    if serving.as_deref() != Some(release::VERSION) {
        return Err(Failure::new(
            Code::RerenderReleaseMismatch,
            cx.text,
            key!("cli.error.rerender_release_mismatch"),
            &[
                ("release", release::VERSION.to_owned()),
                (
                    "serving",
                    serving
                        .unwrap_or_else(|| run.t(key!("cli.posts_rerender.unknown_release"), &[])),
                ),
            ],
        ));
    }
    let mut seen = 0u64;
    let budget = day_budget(crate::plan::stored_only(&db).plan);
    let total = run_batches(&db, dry_run, budget, |b| {
        seen += b.read;
        run.line(
            key!("cli.posts_rerender.batch"),
            &[
                ("read", seen.to_string()),
                ("changed", b.changed.to_string()),
            ],
        );
    })
    .map_err(|e| run.api(&e))?;
    if !dry_run && total.written > 0 {
        d1::bump_content_version_above(&db, 0).map_err(|e| run.api(&e))?;
    }
    summary(&mut run, &total, dry_run, budget);
    Ok(total)
}

fn summary(run: &mut Run, total: &Counts, dry_run: bool, budget: u64) {
    let n = |v: u64| ("count", v.to_string());
    let read = ("read", total.read.to_string());
    if dry_run {
        run.line(
            key!("cli.posts_rerender.dry_run"),
            &[n(total.changed), read],
        );
        let runs = total.rows.div_ceil(budget.max(1)).max(1);
        run.line(
            key!("cli.posts_rerender.estimate"),
            &[
                n(runs),
                ("rows", total.rows.to_string()),
                ("budget", budget.to_string()),
            ],
        );
    } else if total.stopped {
        run.line(
            key!("cli.posts_rerender.stopped"),
            &[n(total.written), ("budget", budget.to_string())],
        );
    } else {
        run.line(key!("cli.posts_rerender.done"), &[n(total.written), read]);
    }
    if !dry_run && total.written < total.changed {
        run.line(
            key!("cli.posts_rerender.edited_meanwhile"),
            &[n(total.changed - total.written)],
        );
    }
    if !total.media_changed.is_empty() {
        let ids: Vec<String> = total.media_changed.iter().map(i64::to_string).collect();
        run.line(
            key!("cli.posts_rerender.media_changed"),
            &[n(ids.len() as u64), ("ids", ids.join(", "))],
        );
    }
}
