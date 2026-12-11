//! The weekly backup's status shapes, spliced into `SHAPES` by `crate::shape`.

use super::{Prop, Shape, Ty, nullable, p};

/// `GET /api/v1/backup` (docs/decisions/2026-12-10-weekly-backup.md): only what the owner needs
/// to trust the copy, never the job's cursor or part hashes. `stale`: the plugin is on and no good
/// copy finished in 9 days (counted from when it was turned on, if none ever did). While the
/// plugin is off, `in_progress` is null and `stale` false.
const STATUS_PROPS: &[Prop] = &[
    p("enabled", Ty::Bool),
    nullable("in_progress", Ty::Shape("backup_progress")),
    nullable("last_ok", Ty::Shape("backup_ok")),
    nullable("last_error", Ty::Shape("backup_error")),
    p("stale", Ty::Bool),
];
/// `phase`: `dump` (writing parts; their total is not known until the end) or `verify` (reading
/// them back: `checked` of `parts`). `started_at` in seconds.
const PROGRESS_PROPS: &[Prop] = &[
    p("phase", Ty::Str),
    p("parts", Ty::Int),
    p("checked", Ty::Int),
    p("started_at", Ty::Int),
];
/// The last good copy: when it finished (seconds), its run id, total bytes and parts, and whether
/// it was encrypted for the owner's key (docs/decisions/2026-12-11-encrypted-backups.md).
const OK_PROPS: &[Prop] = &[
    p("at", Ty::Int),
    p("run", Ty::Str),
    p("bytes", Ty::Int),
    p("parts", Ty::Int),
    p("encrypted", Ty::Bool),
];
/// The last abandoned copy (seconds) and why: `backup.failed`, `backup.schema_changed`,
/// `backup.verify_failed` or `backup.row_too_large`; any other stored reason reads `backup.failed`.
const ERROR_PROPS: &[Prop] = &[p("at", Ty::Int), p("code", Ty::Str)];

pub(super) const STATUS: Shape = Shape {
    name: "backup_status",
    extends: None,
    props: STATUS_PROPS,
};

pub(super) const PROGRESS: Shape = Shape {
    name: "backup_progress",
    extends: None,
    props: PROGRESS_PROPS,
};

pub(super) const OK: Shape = Shape {
    name: "backup_ok",
    extends: None,
    props: OK_PROPS,
};

pub(super) const ERROR: Shape = Shape {
    name: "backup_error",
    extends: None,
    props: ERROR_PROPS,
};
