//! The theme- and plugin-package routes (docs/ARCHITECTURE.md, Theme and plugin packages), spliced into
//! `ROUTES` by `crate::api`. No MCP tools (`tool_name`): raw bodies, and installing code is
//! the owner's call through the CLI or the admin, not an AI tool's.

use super::{
    Body, Field, Method, PLUGINS, Route, RouteId, THEMES, Type, opt, path_name, req, route,
};

/// Installed packages (docs/ARCHITECTURE.md, Theme and plugin packages), every status.
pub(super) const PACKAGE_LIST_ROUTE: Route = route(
    RouteId::PackageList,
    Method::Get,
    "/api/v1/packages",
    THEMES,
    &[],
    200,
    "package_list",
);

/// A package file's raw bytes, named by their SHA-256 (64 lowercase hex): any other bytes
/// are refused (400 `package.invalid`); bytes already stored are not written again.
pub(super) const PACKAGE_BLOB_PUT_ROUTE: Route = Route {
    max_body: crate::package_store::MAX_FILE_BYTES,
    body: Body::Original,
    ..route(
        RouteId::PackageBlobPut,
        Method::Put,
        "/api/v1/packages/blobs/{sha}",
        THEMES,
        &[path_name("sha")],
        204,
        "none",
    )
};

/// Raw body: the theme document (`theme.json` as `blog theme push` builds it) plus `id`.
/// Checked like a push (hash, paths, load, contract `api`); 409 `package.incomplete` names
/// the files (`missing`) not uploaded yet. Installs, never activates.
pub(super) const PACKAGE_THEME_INSTALL_ROUTE: Route = Route {
    max_body: crate::package_store::MAX_THEME_UPLOAD,
    body: Body::Original,
    ..route(
        RouteId::PackageThemeInstall,
        Method::Post,
        "/api/v1/packages/themes",
        THEMES,
        &[],
        201,
        "package",
    )
};

/// Raw body: a package zip (`blog theme pack` or `blog plugin pack`), streamed to the packages
/// module unread by the wasm. Checked as `blog theme verify` does, then as the theme document
/// above (a plugin's: its load and `package_problems`, and its answer adds the `hosts` and
/// `slots` it declares); a signed zip pins its author key to the package id, and a later zip
/// of that id signed by another key, or not signed, is refused (409 `package.key_changed`).
/// Installs, never activates.
pub(super) const PACKAGE_ZIP_INSTALL_ROUTE: Route = Route {
    max_body: crate::package_store::MAX_FILE_BYTES,
    body: Body::Stream,
    ..route(
        RouteId::PackageZipInstall,
        Method::Post,
        "/api/v1/packages/zip",
        THEMES,
        &[],
        201,
        "package",
    )
};

/// `{kind, id, accept_unsigned?}`: installs the update the daily check found for that package
/// (`update` in the list) and activates it when the checked version was active; that version
/// becomes `previous` (activate it again to roll back). Only the address the check accepted is
/// fetched; the zip must match the offer's sha256 and size, keep the id, and be signed by the
/// pinned key when there is one (409 `package.key_changed`). 409 `package.no_update` when there
/// is no update for the version now in place; 409 `package.update_unsigned` for a package with
/// no pinned key until `accept_unsigned: true` is sent. A plugin also needs `plugin.manage`, and
/// a plugin update that declares outside hosts (browser or background) or
/// permissions the replaced version did not is 409 `package.hosts_added` (`extra.hosts` and
/// `extra.permissions_added`, sorted) until `accept_hosts` and `accept_permissions` name exactly
/// those.
/// A theme update that fails to render the site's pages once active is switched back to the
/// version it replaced: still 200, with `reverted` (500 `package.revert_failed` when the switch
/// back fails). Session only: an owner's call in the admin.
pub(super) const PACKAGE_UPDATE_INSTALL_ROUTE: Route = Route {
    session_only: true,
    ..route(
        RouteId::PackageUpdateInstall,
        Method::Post,
        "/api/v1/packages/update",
        THEMES,
        &[
            req("kind", Type::Str),
            req("id", Type::Str),
            opt("accept_unsigned", Type::Bool),
            opt("accept_hosts", Type::Json),
            opt("accept_permissions", Type::Json),
            opt("token", Type::Str),
        ],
        200,
        "package_updated",
    )
};

/// `{id, version}` of an installed theme, or `{"default": true}` for the bundled one. The
/// active theme becomes `previous` (activate it again to roll back) and pages roll over. A
/// package version that fails to render the site's pages once active is not kept: the theme in
/// use before stays, still 200, with `reverted {id, version, back_id, back_version, reason}`
/// (500 `package.revert_failed` when that fails); `{"default": true}` is not tried.
pub(super) const PACKAGE_THEME_ACTIVATE_ROUTE: Route = route(
    RouteId::PackageThemeActivate,
    Method::Put,
    "/api/v1/packages/themes/active",
    THEMES,
    &[
        opt("id", Type::Str),
        opt("version", Type::Str),
        opt("default", Type::Bool),
    ],
    200,
    "package_used",
);

/// `{id, version}` of an installed plugin: that version becomes the plugin's active one (its
/// active version becomes `previous`; activate that again to roll back), or `{id, "off": true}`:
/// the active version becomes `previous`. Several plugins can be active at once, never two of
/// one name (409). Activating does not enable it: Settings > Plugins does. A version that declares
/// outside hosts or permissions the id's active version (else its stopped one, else its
/// `previous` one) did not is 409 `package.hosts_added` (`extra.hosts`, `extra.permissions_added`,
/// sorted) until `accept_hosts` and `accept_permissions` name exactly those; a first activation is
/// not asked.
pub(super) const PACKAGE_PLUGIN_ACTIVATE_ROUTE: Route = route(
    RouteId::PackagePluginActivate,
    Method::Put,
    "/api/v1/packages/plugins/active",
    PLUGINS,
    &[
        opt("id", Type::Str),
        opt("version", Type::Str),
        opt("off", Type::Bool),
        opt("accept_hosts", Type::Json),
        opt("accept_permissions", Type::Json),
        opt("token", Type::Str),
    ],
    200,
    "package_list",
);

/// Path fields of a remove: the id's author and name, and the version.
const REMOVE_FIELDS: &[Field] = &[path_name("author"), path_name("name"), path_name("version")];

/// Removes an installed theme version: its row, its document and the files no other installed
/// version uses. The active and `previous` versions are refused (409 `package.in_use`); a bundled
/// theme is not a package (404). Answers the list.
pub(super) const PACKAGE_THEME_REMOVE_ROUTE: Route = route(
    RouteId::PackageThemeRemove,
    Method::Delete,
    "/api/v1/packages/themes/{author}/{name}/{version}",
    THEMES,
    REMOVE_FIELDS,
    200,
    "package_list",
);

/// Removes an installed plugin version, as the theme route above.
pub(super) const PACKAGE_PLUGIN_REMOVE_ROUTE: Route = route(
    RouteId::PackagePluginRemove,
    Method::Delete,
    "/api/v1/packages/plugins/{author}/{name}/{version}",
    PLUGINS,
    REMOVE_FIELDS,
    200,
    "package_list",
);

const REMOVE_ALL_FIELDS: &[Field] = &[path_name("author"), path_name("name")];

/// Removes a switched-off plugin: every stored version, older ones first; before the last goes,
/// a plugin with a server part is redeployed into the plugin Worker once more, though off, gets
/// `uninstall` (its own hook runs), and its results and install state are forgotten, answered or
/// not; then the plugin Worker is redeployed without it (decisions 2026-12-13-plugin-off-keeps-data,
/// 2026-12-15-plugin-remove-runs-uninstall), with the remembered Cloudflare token, which only an
/// admin session may use (a DELETE carries no body, and a token never goes in a URL; an API
/// token sends its own with the `POST` form below). A failed or refused deploy is logged and
/// does not stop the removal. 409 `package.in_use` while the plugin is switched on,
/// `update.run_busy` while another removal of it runs; a retry after a partial run finishes
/// it; nothing stored is 404. Answers the list.
pub(super) const PACKAGE_PLUGIN_REMOVE_ALL_ROUTE: Route = route(
    RouteId::PackagePluginRemoveAll,
    Method::Delete,
    "/api/v1/packages/plugins/{author}/{name}",
    PLUGINS,
    REMOVE_ALL_FIELDS,
    200,
    "package_list",
);

/// The removal above with a Cloudflare token in the body (`token`, used for this call only and
/// never stored), so the `blog` CLI's owner API token can run the plugin's `uninstall` hook.
/// Without `token` it is the `DELETE` above. No MCP tool: the token must never go through MCP.
pub(super) const PACKAGE_PLUGIN_REMOVE_WITH_TOKEN_ROUTE: Route = route(
    RouteId::PackagePluginRemoveWithToken,
    Method::Post,
    "/api/v1/packages/plugins/{author}/{name}",
    PLUGINS,
    &[
        path_name("author"),
        path_name("name"),
        opt("token", Type::Str),
    ],
    200,
    "package_list",
);

/// Redeploys the blog's plugin Worker `<name>-jobs` with the server parts of every plugin
/// switched on. Body: `token`, a Cloudflare token, used for this call only and never stored;
/// optional for an admin session only (it falls back to the remembered one). Answer: `{parts: [{name, version}], skipped: [{name, reason}], created}`; `created`
/// is true when the Worker did not exist before. Errors: `update.token_missing`,
/// `update.token_invalid`, `update.token_rejected`, `update.account_mismatch`,
/// `update.run_busy`, `update.cloudflare_error`, `update.partial` (it stopped after changing
/// something; running it again finishes; `done` lists the step ids that ran). Not session only: the `blog` CLI calls it with
/// an owner API token. No MCP tool: the token must never go through MCP.
pub(super) const PLUGIN_JOBS_DEPLOY_ROUTE: Route = route(
    RouteId::PluginJobsDeploy,
    Method::Post,
    "/api/v1/plugins/jobs/deploy",
    PLUGINS,
    &[opt("token", Type::Str)],
    200,
    "plugin_jobs_deploy",
);
