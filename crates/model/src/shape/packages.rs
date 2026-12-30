//! The theme-package shapes, spliced into `SHAPES` by `crate::shape`.

use super::{Prop, Shape, Ty, list, nullable, p};

/// An installed package version. `status`: `active`, `previous` (what a rollback activates)
/// or `installed`; `installed_at` in ms. `update`: in the list only, on the row the daily check
/// found an update for (the active one, else the version it checked); absent otherwise, never
/// null on the wire. `auto_update`: in the list only, `true` on every row of a package the owner
/// switched automatic patch updates on for (decision 2026-12-11-package-auto-update); absent when off.
const PACKAGE_PROPS: &[Prop] = &[
    p("kind", Ty::Str),
    p("id", Ty::Str),
    p("version", Ty::Str),
    p("hash", Ty::Str),
    p("status", Ty::Str),
    p("installed_at", Ty::Int),
    nullable("update", Ty::Shape("package_update")),
    nullable("auto_update", Ty::Bool),
    // A plugin's server part, in the list and the upload answer; absent without one.
    nullable("server", Ty::Shape("plugin_server_facts")),
];

/// An update `POST /api/v1/packages/update` can install: its version, the zip's size in bytes
/// and the publisher's changelog (plain text, at most 4,000 characters). `url` and `sha256`: the
/// zip's address and checksum the daily check accepted, so `blog theme update` can fetch it on
/// the owner's computer and hold it to the same checksum; absent on a row cached before they were
/// listed, never null on the wire. `held`: the automatic run left it for the owner's yes (it asks
/// for more); `held_token`: left for a click as it redeploys a running background part.
const UPDATE_PROPS: &[Prop] = &[
    p("version", Ty::Str),
    p("size", Ty::Int),
    p("changelog", Ty::Str),
    p("url", Ty::Str),
    p("sha256", Ty::Str),
    nullable("held", Ty::Bool),
    nullable("held_token", Ty::Bool),
];

/// `theme_api`: the theme document shapes this Worker installs, so `blog` can tell before it
/// uploads whether a pooled document (shape 3) will be read.
const LIST_PROPS: &[Prop] = &[
    p("theme_api", Ty::Shape("package_theme_api")),
    list("packages", Ty::Shape("package")),
];

const THEME_API_PROPS: &[Prop] = &[p("min", Ty::Int), p("max", Ty::Int)];

pub(super) const THEME_API: Shape = Shape {
    name: "package_theme_api",
    extends: None,
    props: THEME_API_PROPS,
};

pub(super) const PACKAGE: Shape = Shape {
    name: "package",
    extends: None,
    props: PACKAGE_PROPS,
};

pub(super) const UPDATE: Shape = Shape {
    name: "package_update",
    extends: None,
    props: UPDATE_PROPS,
};

pub(super) const LIST: Shape = Shape {
    name: "package_list",
    extends: None,
    props: LIST_PROPS,
};

/// What `POST /api/v1/packages/update` answers: the list, then `reverted` when the theme update
/// failed to render the site's own pages and the version it replaced is active again (decision
/// 2026-12-10-update-auto-revert); absent otherwise, never null on the wire.
const UPDATED_PROPS: &[Prop] = &[nullable("reverted", Ty::Shape("package_reverted"))];

/// `version`: the version back in use; `from`: the update that failed; `reason`: the first page
/// that failed and why, for the log (the admin shows its own words).
const REVERTED_PROPS: &[Prop] = &[
    p("version", Ty::Str),
    p("from", Ty::Str),
    p("reason", Ty::Str),
];

pub(super) const UPDATED: Shape = Shape {
    name: "package_updated",
    extends: Some("package_list"),
    props: UPDATED_PROPS,
};

/// What `PUT /api/v1/packages/themes/active` answers: the list, then `reverted` when the theme
/// the owner switched to failed to render the site's pages and the one in use stays (decision
/// 2026-12-11-use-auto-revert). The update route's `reverted` has another shape; a client tells
/// them apart by `id`.
const USED_PROPS: &[Prop] = &[nullable("reverted", Ty::Shape("package_use_reverted"))];

/// `id`, `version`: the theme that failed; `back_id`, `back_version`: what is in use again
/// (empty when the bundled theme); `reason`: the first page that failed and why, for the log.
const USE_REVERTED_PROPS: &[Prop] = &[
    p("id", Ty::Str),
    p("version", Ty::Str),
    p("back_id", Ty::Str),
    p("back_version", Ty::Str),
    p("reason", Ty::Str),
];

pub(super) const USED: Shape = Shape {
    name: "package_used",
    extends: Some("package_list"),
    props: USED_PROPS,
};

pub(super) const USE_REVERTED: Shape = Shape {
    name: "package_use_reverted",
    extends: None,
    props: USE_REVERTED_PROPS,
};

pub(super) const REVERTED: Shape = Shape {
    name: "package_reverted",
    extends: None,
    props: REVERTED_PROPS,
};

/// `POST /api/v1/plugins/jobs/deploy`: the plugin parts now in the Worker, the plugins left
/// out and why, and whether the Worker was created by this call.
const JOBS_DEPLOY_PROPS: &[Prop] = &[
    list("parts", Ty::Shape("plugin_jobs_part")),
    list("skipped", Ty::Shape("plugin_jobs_skipped")),
    p("created", Ty::Bool),
];
const JOBS_PART_PROPS: &[Prop] = &[p("name", Ty::Str), p("version", Ty::Str)];
const JOBS_SKIPPED_PROPS: &[Prop] = &[p("name", Ty::Str), p("reason", Ty::Str)];

pub(super) const JOBS_DEPLOY: Shape = Shape {
    name: "plugin_jobs_deploy",
    extends: None,
    props: JOBS_DEPLOY_PROPS,
};

pub(super) const JOBS_PART: Shape = Shape {
    name: "plugin_jobs_part",
    extends: None,
    props: JOBS_PART_PROPS,
};

pub(super) const JOBS_SKIPPED: Shape = Shape {
    name: "plugin_jobs_skipped",
    extends: None,
    props: JOBS_SKIPPED_PROPS,
};
