//! The theme-package routes (docs/ARCHITECTURE.md, Theme and plugin packages), and [`ROUTES`],
//! the whole `/api/v1` surface: the core table joined with them, so `api.rs` does not grow.

use super::{Body, CORE_ROUTES, Method, Route, RouteId, THEMES, Type, opt, path_name, route};

/// The routes of the core are `CORE_ROUTES` in `api.rs`.
const PACKAGE_ROUTES: &[Route] = &[
    // Installed packages (docs/ARCHITECTURE.md, Theme and plugin packages), every status.
    route(
        RouteId::PackageList,
        Method::Get,
        "/api/v1/packages",
        THEMES,
        &[],
        200,
        "package_list",
    ),
    // A package file's raw bytes, named by their SHA-256 (64 lowercase hex): any other bytes
    // are refused (400 `package.invalid`); bytes already stored are not written again.
    Route {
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
    },
    // Raw body: the theme document (`theme.json` as `blog theme push` builds it) plus `id`.
    // Checked like a push (hash, paths, load, contract `api`); 409 `package.incomplete` names
    // the files (`missing`) not uploaded yet. Installs, never activates.
    Route {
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
    },
    // `{id, version}` of an installed theme, or `{"default": true}` for the bundled one. The
    // active theme becomes `previous` (activate it again to roll back) and pages roll over.
    route(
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
        "package_list",
    ),
];

// The package routes are no MCP tools (`tool_name`): raw bodies, and installing code is the
// owner's call through the CLI or the admin, not an AI tool's.
const COUNT: usize = CORE_ROUTES.len() + PACKAGE_ROUTES.len();

/// The whole `/api/v1` surface.
pub const ROUTES: &[Route] = &join();

const fn join() -> [Route; COUNT] {
    let mut all = [CORE_ROUTES[0]; COUNT];
    let mut i = 0;
    while i < COUNT {
        all[i] = if i < CORE_ROUTES.len() {
            CORE_ROUTES[i]
        } else {
            PACKAGE_ROUTES[i - CORE_ROUTES.len()]
        };
        i += 1;
    }
    all
}
