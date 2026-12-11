//! The weekly backup's status route, spliced into `ROUTES` by `crate::api`.

use super::{Method, PLUGINS, Route, RouteId, route};

/// How the weekly backup plugin is doing (docs/decisions/2026-12-10-weekly-backup.md): the run
/// under way, the last good copy, the last failure and whether the copy is stale. Read only, so a
/// token with `plugin.manage` may ask too (an AI running the blog checks its backups). The job's
/// state is an internal setting: this route is its only way out, and only these fields.
pub(super) const BACKUP_STATUS_ROUTE: Route = route(
    RouteId::BackupStatus,
    Method::Get,
    "/api/v1/backup",
    PLUGINS,
    &[],
    200,
    "backup_status",
);
