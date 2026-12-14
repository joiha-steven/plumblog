//! The plain code lists of `crate::shape`, re-exported there.

/// `PostStatus` in `crates/store`.
pub const POST_STATUSES: &[&str] = &["draft", "scheduled", "published", "trashed"];
/// `CommenterStatus` in `crates/comments`.
pub const COMMENTER_STATUSES: &[&str] = &["new", "trusted", "blocked"];
/// `PostKind` in `crates/store`.
pub const POST_KINDS: &[&str] = &["post", "page"];
/// `CommentStatus` in `crates/store`.
pub const COMMENT_STATUSES: &[&str] = &["pending", "approved", "spam", "trashed"];
/// `WebhookEvent` in `crates/webhook`.
pub const WEBHOOK_EVENTS: &[&str] = &[
    "post.published",
    "post.updated",
    "post.deleted",
    "comment.pending",
    "comment.approved",
    "comment.replied",
];
/// `DeliveryState` in `crates/store`.
pub const DELIVERY_STATES: &[&str] = &["waiting", "retrying", "delivered", "failed"];
/// `plumblog_markdown::WARNING_CODES`.
pub const RENDER_WARNINGS: &[&str] = &["markdown.math_invalid"];
/// Codes of the `notices` a saved post carries: things that did not stop the save but need a
/// follow-up (`crate::sizes`).
pub const NOTICE_CODES: &[&str] = &[crate::sizes::NOTICE_MISSING_SIZES];
/// `plumblog_render::options::FieldType` names, the admin's fixed field set.
pub const OPTION_TYPES: &[&str] = &[
    "short_text",
    "long_text",
    "number",
    "toggle",
    "choice",
    "color",
    "image",
    "list",
];
/// `plumblog_render::options::Format` names: a plugin `long_text` whose value reaches the page
/// unescaped (docs/ARCHITECTURE.md, Plugins and options).
pub const OPTION_FORMATS: &[&str] = &["css", "html"];
/// Where an installed theme comes from: built into the Worker, or `blog theme push`.
pub const THEME_SOURCES: &[&str] = &["embedded", "pushed", "installed"];
/// `plumblog_syslog::EventKind::ALL`, in order.
pub const LOG_KINDS: &[&str] = &[
    "auth.sign_in",
    "auth.sign_in_failed",
    "auth.sign_in_locked",
    "auth.global_cap",
    "auth.password_changed",
    "auth.owner_reset",
    "auth.owner_reset_redeemed",
    "auth.sign_out",
    "auth.passkey_added",
    "auth.passkey_removed",
    "auth.two_step_changed",
    "auth.two_step_failed",
    "auth.token_created",
    "auth.token_revoked",
    "user.created",
    "user.changed",
    "content.changed",
    "settings.changed",
    "theme.changed",
    "plugin.changed",
    "plugin.disabled",
    "system.deploy",
    "system.migration",
    "job.run",
    "webhook.delivery",
    "error",
    "comment.created",
    "comment.moderated",
    "commenter.moderated",
    "media.missing_sizes",
    "api.limit_refused",
    "package.file_missing",
    "theme.engine_output_missing",
    "theme.update_reverted",
    "theme.use_reverted",
    "plugin.event_failed",
    "plugin.over_budget",
    "plugin.unavailable",
    "plugin.log",
    "plugin.install_failed",
];
/// `plumblog_syslog::Severity`, lowest first (also the `level` filter of `GET /api/v1/log`).
pub const LOG_LEVELS: &[&str] = &["info", "warning", "error"];
