//! Theme and plugin option routes.

use super::super::{
    ACTIVE_THEME_NOTE, Access, DECLARATIONS, LIST_LANG, MAX_CODE_OPTION_BODY, Method, OWNER,
    OWNER_VALUE, PLUGINS, Route, RouteId, THEMES, Type, opt, path_name, req, route,
};

pub(super) const ROUTES: &[Route] = &[
    route(
        RouteId::ThemeList,
        Method::Get,
        "/api/v1/themes",
        Access::Read,
        LIST_LANG,
        200,
        "theme_list",
    ),
    // Read like theme option values: what a theme declares shows on reader pages anyway.
    Route {
        note: ACTIVE_THEME_NOTE,
        ..route(
            RouteId::ThemeDeclarations,
            Method::Get,
            "/api/v1/themes/{name}/declarations",
            Access::Read,
            DECLARATIONS,
            200,
            "option_declarations",
        )
    },
    Route {
        note: ACTIVE_THEME_NOTE,
        ..route(
            RouteId::ThemeOptions,
            Method::Get,
            "/api/v1/themes/{name}/options",
            Access::Read,
            OWNER,
            200,
            "values",
        )
    },
    route(
        RouteId::ThemeOptionPut,
        Method::Put,
        "/api/v1/themes/{name}/options/{key}",
        THEMES,
        OWNER_VALUE,
        204,
        "none",
    ),
    route(
        RouteId::ThemeOptionsDelete,
        Method::Delete,
        "/api/v1/themes/{name}/options",
        THEMES,
        OWNER,
        204,
        "none",
    ),
    route(
        RouteId::PluginList,
        Method::Get,
        "/api/v1/plugins",
        Access::Read,
        LIST_LANG,
        200,
        "plugin_list",
    ),
    route(
        RouteId::PluginPut,
        Method::Put,
        "/api/v1/plugins/{name}",
        PLUGINS,
        &[
            path_name("name"),
            req("enabled", Type::Bool),
            opt("token", Type::Str),
        ],
        204,
        "none",
    ),
    // Sends `uninstall` to the plugin Worker (`JOBS`) and drops the part's results and install
    // state: `blog deploy` calls it before a redeploy drops the part's code.
    route(
        RouteId::PluginUninstall,
        Method::Post,
        "/api/v1/plugins/{name}/uninstall",
        PLUGINS,
        OWNER,
        204,
        "none",
    ),
    // Gated like the plugin's option values, which only the same callers may read or write:
    // the declarations are the form for them.
    route(
        RouteId::PluginDeclarations,
        Method::Get,
        "/api/v1/plugins/{name}/declarations",
        PLUGINS,
        DECLARATIONS,
        200,
        "option_declarations",
    ),
    // Plugin options may hold a plugin's secrets: read like they are written.
    route(
        RouteId::PluginOptions,
        Method::Get,
        "/api/v1/plugins/{name}/options",
        PLUGINS,
        OWNER,
        200,
        "values",
    ),
    Route {
        max_body: MAX_CODE_OPTION_BODY,
        ..route(
            RouteId::PluginOptionPut,
            Method::Put,
            "/api/v1/plugins/{name}/options/{key}",
            PLUGINS,
            OWNER_VALUE,
            204,
            "none",
        )
    },
    route(
        RouteId::PluginOptionsDelete,
        Method::Delete,
        "/api/v1/plugins/{name}/options",
        PLUGINS,
        OWNER,
        204,
        "none",
    ),
];
