//! What `blog media clean` prints: the estimate, per-batch lines, D1's totals and the failure
//! an error ends the run with.

use super::{Progress, fail};
use crate::deploy;
use crate::media_clean::{CleanError, internal};
use crate::setup::{Failure, Run};
use crate::text::{Code, Text};
use plumblog_i18n::key;
use plumblog_model::api::{
    MAX_CLEAN_COMMIT_ITEMS, MAX_CLEAN_COMMIT_OBJECTS, MAX_CLEAN_TRASH_HEADS,
};
use plumblog_model::plan::FREE;

/// `n` with this language's thousands separator.
pub(super) fn num(text: &Text, n: usize) -> String {
    text.number(n as u64)
}

/// A plural message's arguments: `count` picks the form, `n` is what is shown.
pub(super) fn counted(text: &Text, n: usize) -> [(&'static str, String); 2] {
    [("count", n.to_string()), ("n", num(text, n))]
}

fn usize_of(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// "2026-09-21 16:00 UTC".
fn utc_minute(ms: i64) -> String {
    let iso = deploy::utc(ms).0;
    format!("{} {} UTC", &iso[..10], &iso[11..16])
}

/// The failure for an error that ended the run: a daily limit says done, left and when to run
/// again; anything else says what failed and what to do.
pub(super) fn stopped(text: &Text, e: &CleanError, done: usize, left: usize) -> Failure {
    let (limit, at) = match e {
        CleanError::DailyQuota => (
            key!("cli.media_clean.limit_upload"),
            text.t(key!("cli.media_clean.midnight_utc"), &[]),
        ),
        CleanError::D1DailyLimit { resets_at } => {
            (key!("cli.media_clean.limit_d1"), utc_minute(*resets_at))
        }
        _ => return failure(text, e),
    };
    fail(
        text,
        Code::MediaCleanStopped,
        key!("cli.error.media_clean_stopped_at"),
        &[
            ("limit", text.t(limit, &[])),
            ("done", num(text, done)),
            ("left", num(text, left)),
            ("at", at),
        ],
    )
}

/// The failure for an error that is not a daily limit.
pub(super) fn failure(text: &Text, e: &CleanError) -> Failure {
    let id = |n: &i64| ("id", n.to_string());
    match e {
        CleanError::Api(a) => Failure::api(a, text),
        CleanError::Unreadable { media_id } => fail(
            text,
            Code::MediaCleanUnreadable,
            key!("cli.error.media_clean_unreadable"),
            &[id(media_id)],
        ),
        CleanError::CopyMismatch { media_id, key } => fail(
            text,
            Code::MediaCleanCopyMismatch,
            key!("cli.error.media_clean_copy_mismatch"),
            &[id(media_id), ("key", key.clone())],
        ),
        CleanError::Missing(list) => fail(
            text,
            Code::MediaCleanMissing,
            key!("cli.error.media_clean_missing"),
            &[("list", list.join("; "))],
        ),
        CleanError::Unrecovered {
            run,
            ids,
            old_keys,
            error,
        } => fail(
            text,
            Code::MediaCleanUnrecovered,
            key!("cli.error.media_clean_unrecovered"),
            &[
                ("run", run.clone()),
                (
                    "ids",
                    ids.iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                ("keys", old_keys.join(", ")),
                ("error", error.clone()),
            ],
        ),
        CleanError::RowInvalid { media_id, reason } => fail(
            text,
            Code::MediaCleanRowInvalid,
            key!("cli.error.media_clean_row_invalid"),
            &[id(media_id), ("reason", reason.clone())],
        ),
        CleanError::Conflict { .. }
        | CleanError::Internal(_)
        | CleanError::DailyQuota
        | CleanError::D1DailyLimit { .. } => internal(text, &e.to_string()),
    }
}

/// D1 rows the run reads besides its batches, from the row counts of the tables a backup dumps.
#[derive(Clone, Copy)]
struct Reads {
    /// The dump reads every row of each table, then the backup's media pass reads `media` again.
    backup: usize,
    /// One COUNT per table (each reads its table), the cost read (about one batch) and the read
    /// of what is left (one pass over `media`).
    estimate: usize,
    /// Each trash pass reads `media` twice (the keys rows use) and the queue; the discard reads
    /// `media` once.
    finish: usize,
}

impl Reads {
    fn new(tables: &[(String, u64)], per_batch: usize, files: usize) -> Self {
        let dumped = tables
            .iter()
            .fold(0_usize, |a, (_, n)| a.saturating_add(usize_of(*n)));
        let media = tables
            .iter()
            .find(|(t, _)| t == "media")
            .map_or(0, |(_, n)| usize_of(*n));
        let calls = files.div_ceil(MAX_CLEAN_TRASH_HEADS).max(1);
        Self {
            backup: dumped.saturating_add(media),
            estimate: dumped.saturating_add(per_batch).saturating_add(media),
            finish: calls
                .saturating_mul(media.saturating_mul(2).saturating_add(files))
                .saturating_add(media),
        }
    }
}

/// What is left, in items, files and bytes, and the posts that show those items.
pub(super) struct Shape {
    pub(super) items: usize,
    pub(super) files: usize,
    pub(super) bytes: u64,
    pub(super) refs: usize,
}

/// D1 rows the run writes: per batch its log row and guard; per item its row and indexes; per
/// file its upload-cap reserve, trash insert and trash delete; per post that shows an item
/// (`post_media`) its row, search row and one revision; and the backup's `last_backup`
/// setting. It is a floor: the rewrite also writes every other revision, comment, bio, series,
/// pending webhook and option that names a moved file, and finding those takes the scans the
/// estimate already reads (the scan counts all rows, not the matching ones). On the drill's
/// shape it gives 26 where D1 counted 18. None of these go through the Worker's own write
/// counter.
fn writes(shape: &Shape, n_batches: usize) -> usize {
    n_batches
        .saturating_mul(3)
        .saturating_add(shape.items.saturating_mul(4))
        .saturating_add(shape.files.saturating_mul(3))
        .saturating_add(shape.refs.saturating_mul(4))
        .saturating_add(1)
}

pub(super) fn estimate(
    run: &mut Run,
    shape: &Shape,
    n_batches: usize,
    per_batch: i64,
    tables: &[(String, u64)],
    cap: i64,
    dir: &str,
) {
    let text = run.cx.text;
    let &Shape {
        items,
        files,
        bytes,
        ..
    } = shape;
    let per_batch = usize::try_from(per_batch).unwrap_or(0);
    let rows = n_batches.saturating_mul(per_batch);
    let reads = Reads::new(tables, per_batch, files);
    let total = rows
        .saturating_add(reads.backup)
        .saturating_add(reads.estimate)
        .saturating_add(reads.finish);
    let free = usize::try_from(FREE.d1_daily_reads).unwrap_or(usize::MAX);
    let days = total.div_ceil(free);
    let written = writes(shape, n_batches);
    let free_writes = usize::try_from(FREE.d1_daily_rows).unwrap_or(usize::MAX);
    let write_days = written.div_ceil(free_writes);
    let cap_u = u64::try_from(cap.max(1)).unwrap_or(1);
    let upload_days = usize::try_from(bytes.div_ceil(cap_u)).unwrap_or(usize::MAX);
    let files_text = text.t(key!("cli.media_clean.files"), &counted(text, files));
    let mut args = counted(text, items).to_vec();
    args.extend([("files", files_text), ("size", text.bytes(bytes))]);
    run.line(key!("cli.media_clean.estimate_items"), &args);
    let mut args = counted(text, n_batches).to_vec();
    args.extend([
        ("max_items", num(text, MAX_CLEAN_COMMIT_ITEMS)),
        ("max_files", num(text, MAX_CLEAN_COMMIT_OBJECTS)),
    ]);
    run.line(key!("cli.media_clean.estimate_batches"), &args);
    run.line(
        key!("cli.media_clean.estimate_rows"),
        &[
            ("per_batch", num(text, per_batch)),
            ("rows", num(text, rows)),
        ],
    );
    run.line(
        key!("cli.media_clean.estimate_reads"),
        &[
            ("backup", num(text, reads.backup)),
            ("estimate", num(text, reads.estimate)),
            ("finish", num(text, reads.finish)),
            ("total", num(text, total)),
        ],
    );
    let mut args = counted(text, days.max(1)).to_vec();
    args.push(("free", num(text, free)));
    run.line(key!("cli.media_clean.estimate_free"), &args);
    let mut args = counted(text, write_days.max(1)).to_vec();
    args.extend([
        ("rows", num(text, written)),
        ("free", num(text, free_writes)),
    ]);
    run.line(key!("cli.media_clean.estimate_writes"), &args);
    run.line(key!("cli.media_clean.estimate_paid"), &[]);
    let mut args = counted(text, upload_days.max(1)).to_vec();
    args.push(("cap", text.bytes(cap_u)));
    run.line(key!("cli.media_clean.estimate_upload"), &args);
    if days > 1 || write_days > 1 || upload_days > 1 {
        run.line(key!("cli.media_clean.estimate_days"), &[]);
    }
    run.line(
        key!("cli.media_clean.estimate_backup"),
        &[("dir", dir.to_string())],
    );
}

/// One batch landed: its line, with D1's rows when the reply carried them.
pub(super) fn batch_done(
    run: &mut Run,
    p: &mut Progress,
    rows: Option<(u64, u64)>,
    (b, total, left): (usize, usize, usize),
) {
    let text = run.cx.text;
    let mut args = vec![
        ("b", num(text, b)),
        ("total", num(text, total)),
        ("left", num(text, left)),
    ];
    let line = if let Some((read, written)) = rows {
        p.measured += 1;
        p.d1_read = p.d1_read.saturating_add(read);
        p.d1_written = p.d1_written.saturating_add(written);
        args.push(("read", num(text, usize_of(read))));
        args.push(("written", num(text, usize_of(written))));
        key!("cli.media_clean.batch_done")
    } else {
        key!("cli.media_clean.batch_done_unmeasured")
    };
    run.line(line, &args);
}

/// D1's totals next to the estimate, for the batches that were measured.
pub(super) fn d1_total(run: &mut Run, p: &Progress, per_batch: i64) {
    if p.measured == 0 {
        return;
    }
    let text = run.cx.text;
    let mut args = vec![
        ("read", num(text, usize_of(p.d1_read))),
        ("written", num(text, usize_of(p.d1_written))),
        ("measured", num(text, p.measured)),
        ("batches", num(text, p.committed)),
    ];
    let line = match usize::try_from(per_batch).unwrap_or(0) {
        0 => key!("cli.media_clean.d1_total_no_estimate"),
        n => {
            args.push(("estimate", num(text, n.saturating_mul(p.measured))));
            key!("cli.media_clean.d1_total")
        }
    };
    run.line(line, &args);
}

#[cfg(test)]
mod tests {
    use super::{Shape, writes};

    /// The drill's run (one batch of 2 images, 2 files, shown by 2 posts): D1 counted 18 rows
    /// written; the estimate must not be under that.
    #[test]
    fn writes_on_the_drill_shape() {
        let drill = Shape {
            items: 2,
            files: 2,
            bytes: 0,
            refs: 2,
        };
        assert_eq!(writes(&drill, 1), 26);
        assert!(writes(&drill, 1) >= 18);
    }
}
