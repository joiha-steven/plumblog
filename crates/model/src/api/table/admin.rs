//! Users, invites, log, stats, redirects, settings and site icon routes.

use super::super::{
    Access, BY_ID, Body, ICON_PUT_NOTE, ID, INVITE_CREATE, LOG, MAX_ICON_PNG_BODY, Method,
    PAGE_FILTERS, Permission, Route, RouteId, SESSION_ONLY_SETTINGS, SETTINGS, SETUP_ONLY_NOTE,
    STATS_POST, STATS_RANGE, TZ_RESOLVE, Type, USER_DELETE, USER_DISABLED, USER_ROLE, VALUE, opt,
    path, path_name, query_req, req, route, user_admin,
};

pub(super) const ROUTES: &[Route] = &[
    route(
        RouteId::UserList,
        Method::Get,
        "/api/v1/users",
        Access::Require(Permission::ManageUsers),
        BY_ID,
        200,
        "user_page",
    ),
    // Newest first. `level` is a minimum (`warning` or `error`; `info` is no filter); `q`
    // matches a request id exactly or text of the entry's subject and fields.
    route(
        RouteId::LogList,
        Method::Get,
        "/api/v1/log",
        Access::Require(Permission::ViewSystemLog),
        LOG,
        200,
        "log_page",
    ),
    // Site analytics for a day range (default the last 7 days, at most 400): totals, the
    // previous period, days, top posts and breakdowns. Any signed-in caller (a read token
    // too) may read. `plugin_on` / `connected` say why there are no numbers; `error` that the
    // live part (today, the last 5 minutes) failed while the stored days still answered.
    route(
        RouteId::StatsGet,
        Method::Get,
        "/api/v1/stats",
        Access::Read,
        STATS_RANGE,
        200,
        "stats_report",
    ),
    // The same range for one post, with where its readers came from (last 90 days only).
    route(
        RouteId::StatsPost,
        Method::Get,
        "/api/v1/stats/posts/{id}",
        Access::Read,
        STATS_POST,
        200,
        "stats_post_report",
    ),
    user_admin(
        RouteId::UserRole,
        Method::Put,
        "/api/v1/users/{id}/role",
        USER_ROLE,
        200,
        "user",
    ),
    user_admin(
        RouteId::UserDisabled,
        Method::Put,
        "/api/v1/users/{id}/disabled",
        USER_DISABLED,
        200,
        "user",
    ),
    user_admin(
        RouteId::UserDelete,
        Method::Delete,
        "/api/v1/users/{id}",
        USER_DELETE,
        204,
        "none",
    ),
    user_admin(
        RouteId::InviteList,
        Method::Get,
        "/api/v1/invites",
        &[],
        200,
        "invite_list",
    ),
    user_admin(
        RouteId::InviteCreate,
        Method::Post,
        "/api/v1/invites",
        INVITE_CREATE,
        201,
        "invite_created",
    ),
    user_admin(
        RouteId::InviteRevoke,
        Method::Delete,
        "/api/v1/invites/{id}",
        ID,
        204,
        "none",
    ),
    route(
        RouteId::RedirectList,
        Method::Get,
        "/api/v1/redirects",
        Access::Read,
        PAGE_FILTERS,
        200,
        "redirect_list",
    ),
    route(
        RouteId::RedirectPut,
        Method::Put,
        "/api/v1/redirects",
        SETTINGS,
        &[
            req("from", Type::Str),
            req("to", Type::Str),
            opt("replaces", Type::Str),
        ],
        204,
        "none",
    ),
    route(
        RouteId::RedirectDelete,
        Method::Delete,
        "/api/v1/redirects",
        SETTINGS,
        &[query_req("from", Type::Str)],
        204,
        "none",
    ),
    route(
        RouteId::SettingList,
        Method::Get,
        "/api/v1/settings",
        Access::Read,
        &[],
        200,
        "values",
    ),
    // The one list of site time zones the admin offers: what `site_timezone` accepts.
    route(
        RouteId::TimezoneList,
        Method::Get,
        "/api/v1/timezones",
        Access::Read,
        TZ_RESOLVE,
        200,
        "timezone_list",
    ),
    Route {
        session_only_keys: SESSION_ONLY_SETTINGS,
        note: SETUP_ONLY_NOTE,
        ..route(
            RouteId::SettingPut,
            Method::Put,
            "/api/v1/settings/{key}",
            SETTINGS,
            VALUE,
            204,
            "none",
        )
    },
    Route {
        session_only_keys: SESSION_ONLY_SETTINGS,
        note: SETUP_ONLY_NOTE,
        ..route(
            RouteId::SettingDelete,
            Method::Delete,
            "/api/v1/settings/{key}",
            SETTINGS,
            &[path_name("key")],
            204,
            "none",
        )
    },
    // The admin draws the PNG icons (the Worker has no font or rasterizer) and uploads them;
    // the status says what to draw and which sizes are stale.
    route(
        RouteId::SiteIcons,
        Method::Get,
        "/api/v1/site/icons",
        SETTINGS,
        &[],
        200,
        "site_icons",
    ),
    Route {
        max_body: MAX_ICON_PNG_BODY,
        body: Body::Original,
        note: ICON_PUT_NOTE,
        ..route(
            RouteId::SiteIconPut,
            Method::Put,
            "/api/v1/site/icons/{size}",
            SETTINGS,
            &[path("size"), query_req("hash", Type::Str)],
            204,
            "none",
        )
    },
];
