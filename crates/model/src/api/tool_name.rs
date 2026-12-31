//! Which routes are MCP tools, re-exported by `crate::api`.

use super::RouteId;

/// The MCP tool name of a route, or `None` when the route is not a tool (docs/ARCHITECTURE.md,
/// MCP). Exhaustive on purpose: a route added to the table without this decision does not
/// compile. Names are the id in snake case.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one arm per route, exhaustive on purpose"
)]
pub const fn tool_name(id: RouteId) -> Option<&'static str> {
    match id {
        // Reference: `tools/list` already is the schema. MediaUpload: the body is raw image
        // bytes, which a JSON-RPC message cannot carry.
        // MediaOriginal: raw image bytes back. MediaVariant, SiteIconPut: raw bytes in. The
        // upload in parts: raw part bodies, so the routes around it are no use to MCP either.
        // User admin and the updater are session only, and MCP is token only: no tool could
        // ever be allowed. The plugin deploy takes a Cloudflare token, which must never go
        // through MCP.
        RouteId::PackageList
        | RouteId::PackageBlobPut
        | RouteId::PackageThemeInstall
        | RouteId::PackageZipInstall
        | RouteId::PackageUpdateInstall
        | RouteId::PackageThemeActivate
        | RouteId::PackagePluginActivate
        | RouteId::PackageThemeRemove
        | RouteId::PackagePluginRemove
        | RouteId::PackagePluginRemoveAll
        | RouteId::PackagePluginRemoveWithToken
        | RouteId::PluginJobsDeploy
        | RouteId::Reference
        | RouteId::MediaUpload
        | RouteId::MediaUploadStart
        | RouteId::MediaUploadGet
        | RouteId::MediaUploadPart
        | RouteId::MediaUploadComplete
        | RouteId::MediaUploadAbort
        | RouteId::MediaOriginal
        | RouteId::MediaVariant
        | RouteId::SiteIconPut
        | RouteId::UserRole
        | RouteId::UserDisabled
        | RouteId::UserDelete
        | RouteId::InviteList
        | RouteId::InviteCreate
        | RouteId::InviteRevoke
        | RouteId::UpdateStatus
        | RouteId::UpdateToken
        | RouteId::UpdateTokenView
        | RouteId::UpdateTurnstile
        | RouteId::UpdateRun
        | RouteId::UpdateProbe => None,
        RouteId::Me => Some("me"),
        RouteId::MediaUncleaned => Some("media_uncleaned"),
        RouteId::BackupStatus => Some("backup_status"),
        RouteId::CommentList => Some("comment_list"),
        RouteId::CommentQueue => Some("comment_queue"),
        RouteId::CommentCounts => Some("comment_counts"),
        RouteId::CommentReply => Some("comment_reply"),
        RouteId::CommentSetup => Some("comment_setup"),
        RouteId::CommenterShow => Some("commenter_show"),
        RouteId::CommenterSetStatus => Some("commenter_set_status"),
        RouteId::CommentModerate => Some("comment_moderate"),
        RouteId::CommentDelete => Some("comment_delete"),
        RouteId::WebhookList => Some("webhook_list"),
        RouteId::WebhookCreate => Some("webhook_create"),
        RouteId::WebhookUpdate => Some("webhook_update"),
        RouteId::WebhookDelete => Some("webhook_delete"),
        RouteId::WebhookRotateSecret => Some("webhook_rotate_secret"),
        RouteId::UserList => Some("user_list"),
        RouteId::LogList => Some("log_list"),
        RouteId::StatsGet => Some("stats_get"),
        RouteId::StatsPost => Some("stats_post"),
        RouteId::PostList => Some("post_list"),
        RouteId::PostGet => Some("post_get"),
        RouteId::PostCreate => Some("post_create"),
        RouteId::PostUpdate => Some("post_update"),
        RouteId::PostTrash => Some("post_trash"),
        RouteId::PostRestore => Some("post_restore"),
        RouteId::PostDelete => Some("post_delete"),
        RouteId::TagList => Some("tag_list"),
        RouteId::TagTop => Some("tag_top"),
        RouteId::TagSections => Some("tag_sections"),
        RouteId::TagSectionsSet => Some("tag_sections_set"),
        RouteId::TagGet => Some("tag_get"),
        RouteId::TagCreate => Some("tag_create"),
        RouteId::TagUpdate => Some("tag_update"),
        RouteId::TagDelete => Some("tag_delete"),
        RouteId::TagUsage => Some("tag_usage"),
        RouteId::TagMerge => Some("tag_merge"),
        RouteId::SeriesList => Some("series_list"),
        RouteId::SeriesGet => Some("series_get"),
        RouteId::SeriesCreate => Some("series_create"),
        RouteId::SeriesUpdate => Some("series_update"),
        RouteId::SeriesDelete => Some("series_delete"),
        RouteId::SeriesUsage => Some("series_usage"),
        RouteId::SeriesMerge => Some("series_merge"),
        RouteId::MediaList => Some("media_list"),
        RouteId::MediaGet => Some("media_get"),
        RouteId::MediaUsage => Some("media_usage"),
        RouteId::MediaUpdate => Some("media_update"),
        RouteId::MediaDelete => Some("media_delete"),
        RouteId::RedirectList => Some("redirect_list"),
        RouteId::RedirectPut => Some("redirect_put"),
        RouteId::RedirectDelete => Some("redirect_delete"),
        RouteId::SettingList => Some("setting_list"),
        RouteId::SettingPut => Some("setting_put"),
        RouteId::SettingDelete => Some("setting_delete"),
        RouteId::TimezoneList => Some("timezone_list"),
        RouteId::SiteIcons => Some("site_icons"),
        RouteId::ThemeList => Some("theme_list"),
        RouteId::ThemeDeclarations => Some("theme_declarations"),
        RouteId::ThemeOptions => Some("theme_options"),
        RouteId::ThemeOptionPut => Some("theme_option_put"),
        RouteId::ThemeOptionsDelete => Some("theme_options_delete"),
        RouteId::PluginList => Some("plugin_list"),
        RouteId::PluginPut => Some("plugin_put"),
        RouteId::PluginUninstall => Some("plugin_uninstall"),
        RouteId::PluginDeclarations => Some("plugin_declarations"),
        RouteId::PluginOptions => Some("plugin_options"),
        RouteId::PluginOptionPut => Some("plugin_option_put"),
        RouteId::PluginOptionsDelete => Some("plugin_options_delete"),
    }
}
