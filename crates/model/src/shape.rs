//! The JSON shapes `/api/v1` answers with, described once so the admin's TypeScript is
//! generated (see `ts.rs`) instead of hand-written. The Worker still writes the JSON by hand
//! (`crates/worker/src/api/v1/posts.rs`); keep both in step, key for key and in order.
//! The code lists mirror enums of crates that model cannot depend on; `crates/store` has a
//! test that they stay equal.

/// `PostStatus` in `crates/store`.
pub const POST_STATUSES: &[&str] = &["draft", "scheduled", "published", "trashed"];
/// `PostKind` in `crates/store`.
pub const POST_KINDS: &[&str] = &["post", "page"];
/// `CommentStatus` in `crates/store`.
pub const COMMENT_STATUSES: &[&str] = &["pending", "approved", "spam", "trashed"];
/// `WebhookEvent` in `crates/webhook`.
pub const WEBHOOK_EVENTS: &[&str] = &["post.published", "post.updated", "post.deleted"];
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
pub const THEME_SOURCES: &[&str] = &["embedded", "pushed"];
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
    "media.missing_sizes",
    "api.limit_refused",
];
/// `plumblog_syslog::Severity`, lowest first (also the `level` filter of `GET /api/v1/log`).
pub const LOG_LEVELS: &[&str] = &["info", "warning", "error"];

/// A named list of string codes and the TypeScript names it is emitted under.
#[derive(Clone, Copy, Debug)]
pub struct CodeList {
    /// The TS constant, e.g. `POST_STATUSES`; also what shape descriptors say (`code:<it>`).
    pub constant: &'static str,
    /// The TS union type, e.g. `PostStatus`.
    pub ty: &'static str,
    pub values: &'static [&'static str],
}

pub const CODE_LISTS: &[CodeList] = &[
    CodeList {
        constant: "POST_STATUSES",
        ty: "PostStatus",
        values: POST_STATUSES,
    },
    CodeList {
        constant: "POST_KINDS",
        ty: "PostKind",
        values: POST_KINDS,
    },
    CodeList {
        constant: "COMMENT_STATUSES",
        ty: "CommentStatus",
        values: COMMENT_STATUSES,
    },
    CodeList {
        constant: "WEBHOOK_EVENTS",
        ty: "WebhookEvent",
        values: WEBHOOK_EVENTS,
    },
    CodeList {
        constant: "DELIVERY_STATES",
        ty: "DeliveryState",
        values: DELIVERY_STATES,
    },
    CodeList {
        constant: "RENDER_WARNINGS",
        ty: "RenderWarning",
        values: RENDER_WARNINGS,
    },
    CodeList {
        constant: "NOTICE_CODES",
        ty: "NoticeCode",
        values: NOTICE_CODES,
    },
    CodeList {
        constant: "OPTION_TYPES",
        ty: "OptionType",
        values: OPTION_TYPES,
    },
    CodeList {
        constant: "OPTION_FORMATS",
        ty: "OptionFormat",
        values: OPTION_FORMATS,
    },
    CodeList {
        constant: "THEME_SOURCES",
        ty: "ThemeSource",
        values: THEME_SOURCES,
    },
    CodeList {
        constant: "LOG_KINDS",
        ty: "LogKind",
        values: LOG_KINDS,
    },
    CodeList {
        constant: "LOG_LEVELS",
        ty: "LogLevel",
        values: LOG_LEVELS,
    },
];

/// `ErrorCode::ALL`: its constant is emitted by `ts.rs` on its own, so `values` stays empty
/// here and this entry only names it for shapes.
const ERROR_CODES: CodeList = CodeList {
    constant: "ERROR_CODES",
    ty: "ErrorCode",
    values: &[],
};

/// The code list named `constant`.
#[must_use]
pub fn code_list(constant: &str) -> Option<&'static CodeList> {
    CODE_LISTS
        .iter()
        .find(|l| l.constant == constant)
        .or((constant == ERROR_CODES.constant).then_some(&ERROR_CODES))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Str,
    Int,
    /// Any JSON number, fractions included (option limits).
    Num,
    Bool,
    /// Any JSON value (an option's default, whose type follows its field type).
    Json,
    /// A string from the code list with this constant name.
    Code(&'static str),
    /// Another shape, by name.
    Shape(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Prop {
    pub name: &'static str,
    pub ty: Ty,
    pub list: bool,
    pub null: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    /// `snake_case`; the TS interface is its `PascalCase`.
    pub name: &'static str,
    /// A shape whose props come first.
    pub extends: Option<&'static str>,
    /// Own props, in the order the Worker writes them.
    pub props: &'static [Prop],
}

const fn p(name: &'static str, ty: Ty) -> Prop {
    Prop {
        name,
        ty,
        list: false,
        null: false,
    }
}
const fn nullable(name: &'static str, ty: Ty) -> Prop {
    Prop {
        name,
        ty,
        list: false,
        null: true,
    }
}
const fn list(name: &'static str, ty: Ty) -> Prop {
    Prop {
        name,
        ty,
        list: true,
        null: false,
    }
}

const SUMMARY: &[Prop] = &[
    p("id", Ty::Int),
    p("kind", Ty::Code("POST_KINDS")),
    p("translation_group", Ty::Int),
    p("lang", Ty::Str),
    p("slug", Ty::Str),
    p("status", Ty::Code("POST_STATUSES")),
    nullable("trashed_from", Ty::Code("POST_STATUSES")),
    nullable("published_at", Ty::Int),
    p("author_id", Ty::Int),
    p("title", Ty::Str),
    p("excerpt", Ty::Str),
    p("excerpt_auto", Ty::Bool),
    p("word_count", Ty::Int),
    p("reading_minutes", Ty::Int),
    p("pinned", Ty::Bool),
    p("comments_enabled", Ty::Bool),
    nullable("cover_media_id", Ty::Int),
    nullable("series_id", Ty::Int),
    nullable("series_position", Ty::Int),
    p("created_at", Ty::Int),
    p("updated_at", Ty::Int),
    p("version", Ty::Int),
    list("tags", Ty::Int),
];

const FULL: &[Prop] = &[
    // The names of `tags`, same order: the editor draws its tag chips from the post it opens.
    list("tag_names", Ty::Str),
    // The writer's word goal (1 to 1,000,000), or null; only for people who can edit the post.
    nullable("word_goal", Ty::Int),
    p("markdown", Ty::Str),
    p("html", Ty::Str),
    list("media_ids", Ty::Int),
    list("warnings", Ty::Code("RENDER_WARNINGS")),
    list("notices", Ty::Shape("notice")),
];

/// Not a render warning: a save that went through but leaves work, with the ids it concerns
/// (`media.missing_sizes`: media the post shows that has no resized copies). Empty when none.
const NOTICE: &[Prop] = &[p("code", Ty::Code("NOTICE_CODES")), list("ids", Ty::Int)];

/// One row of the list: the group's post plus every version of the group (any status), so the
/// list can show which languages exist and open one by id.
const ROW: &[Prop] = &[list("langs", Ty::Shape("post_lang"))];

const POST_LANG: &[Prop] = &[
    p("id", Ty::Int),
    p("lang", Ty::Str),
    p("status", Ty::Code("POST_STATUSES")),
];

/// `GET /api/v1/posts/{id}` adds every version of the post's group, itself included, any
/// status, by language.
const READ: &[Prop] = &[list("translations", Ty::Shape("post_translation"))];

const POST_TRANSLATION: &[Prop] = &[
    p("id", Ty::Int),
    p("lang", Ty::Str),
    p("title", Ty::Str),
    p("status", Ty::Code("POST_STATUSES")),
    p("slug", Ty::Str),
];

const PAGE: &[Prop] = &[
    list("posts", Ty::Shape("post_row")),
    nullable("next_cursor", Ty::Str),
    nullable("counts", Ty::Shape("post_counts")),
];

/// Posts per status; every key is always there. Each count stops at `cap`: a count equal
/// to it means that many or more.
const COUNTS: &[Prop] = &[
    p("draft", Ty::Int),
    p("scheduled", Ty::Int),
    p("published", Ty::Int),
    p("trashed", Ty::Int),
    p("cap", Ty::Int),
];

/// The most used tags (`GET /api/v1/tags/top`) and whether the site has other tags.
const TAG_TOP: &[Prop] = &[list("tags", Ty::Shape("tag_use")), p("more", Ty::Bool)];

/// A tag and its posts (kind post, not trashed); `capped`: `posts` is a lower bound.
const TAG_USE: &[Prop] = &[
    p("id", Ty::Int),
    p("slug", Ty::Str),
    p("name", Ty::Str),
    p("posts", Ty::Int),
    p("capped", Ty::Bool),
];

/// How many posts (kind post, not trashed) carry a tag or are in a series, exactly
/// (`GET /api/v1/tags/{id}/usage`, `/series/{id}/usage`).
const TAXON_USAGE: &[Prop] = &[p("posts", Ty::Int)];

/// Every comment, any status (`GET /api/v1/comments`, for export).
const COMMENT: &[Prop] = &[
    p("id", Ty::Int),
    p("post_id", Ty::Int),
    nullable("parent_id", Ty::Int),
    p("author_name", Ty::Str),
    p("body", Ty::Str),
    // `None` for rows from before migration 0004.
    nullable("body_html", Ty::Str),
    p("status", Ty::Code("COMMENT_STATUSES")),
    p("created_at", Ty::Int),
];

const COMMENT_PAGE: &[Prop] = &[
    list("comments", Ty::Shape("comment")),
    nullable("next_cursor", Ty::Str),
];

/// A comment in the moderation queue (`GET /api/v1/comments/queue`): what a moderator needs
/// to decide, with its post for context. `body_html` is the sanitized rendering readers see.
const COMMENT_QUEUE_ITEM: &[Prop] = &[
    p("id", Ty::Int),
    p("post_id", Ty::Int),
    p("post_title", Ty::Str),
    p("post_status", Ty::Code("POST_STATUSES")),
    // `null` unless the post is published: a draft, scheduled or trashed post has no page.
    nullable("post_url", Ty::Str),
    p("author_name", Ty::Str),
    p("body_html", Ty::Str),
    p("status", Ty::Code("COMMENT_STATUSES")),
    p("created_at", Ty::Int),
];

const COMMENT_QUEUE_PAGE: &[Prop] = &[
    list("comments", Ty::Shape("comment_queue_item")),
    nullable("next_cursor", Ty::Str),
];

/// Comments per status; every key is always there.
const COMMENT_COUNTS: &[Prop] = &[
    p("pending", Ty::Int),
    p("approved", Ty::Int),
    p("spam", Ty::Int),
    p("trashed", Ty::Int),
    p("cap", Ty::Int),
];

/// Today's upload cap and use (UTC day); `resets_at` is the next 00:00 UTC in ms.
const UPLOAD_USAGE: &[Prop] = &[
    p("used_bytes", Ty::Int),
    p("limit_bytes", Ty::Int),
    p("left_bytes", Ty::Int),
    p("resets_at", Ty::Int),
    // The upload in parts: the largest file (`media_file_max_bytes`) and the size of a part.
    p("file_max_bytes", Ty::Int),
    p("part_bytes", Ty::Int),
];

/// An upload in parts: `done` the part numbers stored, ascending; `media` the item once
/// completed, else null; `expires_at` (ms) when the cron aborts it if still not completed.
const MEDIA_UPLOAD: &[Prop] = &[
    p("id", Ty::Int),
    p("bytes", Ty::Int),
    p("part_bytes", Ty::Int),
    p("parts", Ty::Int),
    list("done", Ty::Int),
    nullable("media", Ty::Int),
    p("expires_at", Ty::Int),
];

/// A staged copy of one part of a media item; all null when the item is already `clean`.
/// `sha256` only for a size (the original is not hashed); `etag` is what commit checks the
/// original by.
const MEDIA_CLEAN_STAGE: &[Prop] = &[
    p("clean", Ty::Bool),
    nullable("key", Ty::Str),
    nullable("bytes", Ty::Int),
    nullable("sha256", Ty::Str),
    nullable("etag", Ty::Str),
    nullable("stem", Ty::Str),
];
/// Old object keys the commit queued in `media_trash` (the trash route deletes them).
/// `d1_rows_*`: what D1 counted for the commit's batch (0 when nothing was committed).
const MEDIA_CLEAN_COMMIT: &[Prop] = &[
    list("old_keys_left", Ty::Str),
    p("d1_rows_read", Ty::Int),
    p("d1_rows_written", Ty::Int),
];
const MEDIA_CLEAN_DISCARD: &[Prop] = &[
    list("deleted", Ty::Str),
    list("in_use", Ty::Str),
    list("young", Ty::Str),
    list("failed", Ty::Str),
];
const MEDIA_CLEAN_TRASH: &[Prop] = &[
    list("deleted", Ty::Str),
    list("failed", Ty::Str),
    p("more", Ty::Bool),
    list("young", Ty::Str),
];
/// What is left to clean (`GET /api/v1/media/clean/status`).
const MEDIA_CLEAN_STATUS: &[Prop] = &[
    p("left", Ty::Int),
    p("objects_left", Ty::Int),
    nullable("rows_per_batch", Ty::Int),
    p("trash_queued", Ty::Int),
    p("files_kept", Ty::Int),
];

/// A webhook as `GET /api/v1/webhooks` answers it: never its signing secret.
const WEBHOOK: &[Prop] = &[
    p("id", Ty::Int),
    p("url", Ty::Str),
    list("events", Ty::Code("WEBHOOK_EVENTS")),
    p("enabled", Ty::Bool),
    p("created_at", Ty::Int),
];

/// `POST /api/v1/webhooks`: the webhook plus its `whsec_` signing secret, in this answer
/// only (it is stored sealed and never shown again).
const WEBHOOK_CREATED: &[Prop] = &[p("secret", Ty::Str)];

/// A webhook's newest delivery, without its payload. `event` is the stored code (a row from a
/// newer version may hold one this admin does not know). `error` is a failure code of the
/// sender (`redirect`, `status`, `timeout`, `network`, ...), `status` the HTTP status if one
/// came back. `created_at` is when it was queued.
const WEBHOOK_DELIVERY: &[Prop] = &[
    p("event", Ty::Str),
    p("created_at", Ty::Int),
    p("state", Ty::Code("DELIVERY_STATES")),
    p("attempts", Ty::Int),
    nullable("status", Ty::Int),
    nullable("error", Ty::Str),
];

/// A webhook in the list: the webhook plus its newest delivery, `null` before the first.
const WEBHOOK_ITEM: &[Prop] = &[nullable("last_delivery", Ty::Shape("webhook_delivery"))];

const WEBHOOK_LIST: &[Prop] = &[list("webhooks", Ty::Shape("webhook_item"))];

/// A user as `GET /api/v1/users` answers it: never the password hash, sessions, passkeys or
/// tokens. `role` is a `Role` code (`ROLES` in the TS), which is emitted from the enum, not
/// from a code list here.
const USER: &[Prop] = &[
    p("id", Ty::Int),
    p("login", Ty::Str),
    p("slug", Ty::Str),
    p("display_name", Ty::Str),
    p("bio", Ty::Str),
    p("role", Ty::Str),
    nullable("disabled_at", Ty::Int),
    p("created_at", Ty::Int),
    p("updated_at", Ty::Int),
];

const USER_PAGE: &[Prop] = &[
    list("users", Ty::Shape("user")),
    nullable("next_cursor", Ty::Str),
];

/// `GET /api/v1/timezones`: every canonical IANA name `site_timezone` accepts, sorted; `resolved` is
/// the canonical name of `?resolve=` (an alias such as `Asia/Saigon` or a name already canonical),
/// null for none or an unknown name.
const TIMEZONE_LIST: &[Prop] = &[list("timezones", Ty::Str), nullable("resolved", Ty::Str)];

/// `GET /api/v1/themes`: the embedded default and the pushed theme, if one is bound.
const THEME_LIST: &[Prop] = &[list("themes", Ty::Shape("theme_info"))];

/// `available` is false only for a pushed theme that did not load (the default renders).
const THEME_INFO: &[Prop] = &[
    p("name", Ty::Str),
    // `meta.name` from its own locales in `?lang=`; `name` is the id (folder).
    nullable("title", Ty::Str),
    nullable("version", Ty::Str),
    nullable("description", Ty::Str),
    nullable("author", Ty::Str),
    p("active", Ty::Bool),
    p("source", Ty::Code("THEME_SOURCES")),
    p("available", Ty::Bool),
];

/// `GET /api/v1/plugins`: every bundled plugin, then stored states of plugins no longer bundled.
const PLUGIN_LIST: &[Prop] = &[list("plugins", Ty::Shape("plugin_info"))];

/// `available` is false for a stored state whose plugin is no longer bundled; its version,
/// description and author are then null. `enabled` is false and `updated_at` null for a
/// bundled plugin that was never switched.
const PLUGIN_INFO: &[Prop] = &[
    p("name", Ty::Str),
    // `meta.name` from its own locales in `?lang=`; `name` is the id (folder).
    nullable("title", Ty::Str),
    nullable("version", Ty::Str),
    nullable("description", Ty::Str),
    nullable("author", Ty::Str),
    p("enabled", Ty::Bool),
    nullable("disabled_reason", Ty::Str),
    nullable("updated_at", Ty::Int),
    p("available", Ty::Bool),
    // Worker bindings its plugin.toml `requires` that the deployment lacks; any: not active.
    list("missing", Ty::Str),
];

/// A theme's or plugin's option declarations, serialised from `plumblog_render`'s own types
/// (`Schema::declarations`), with text in `lang`.
const DECLARATIONS: &[Prop] = &[
    p("name", Ty::Str),
    nullable("version", Ty::Str),
    p("lang", Ty::Str),
    list("groups", Ty::Shape("option_group")),
    list("options", Ty::Shape("option_declaration")),
];

const OPTION_GROUP: &[Prop] = &[
    p("key", Ty::Str),
    p("label", Ty::Str),
    nullable("help", Ty::Str),
    p("label_key", Ty::Str),
    nullable("help_key", Ty::Str),
    nullable("icon", Ty::Str),
];

/// Limits are the ones the write check applies (`max_len`, `max_items` filled in when the
/// declaration leaves them out); `null` where the type has none.
const OPTION_DECLARATION: &[Prop] = &[
    p("key", Ty::Str),
    p("label", Ty::Str),
    nullable("help", Ty::Str),
    p("type", Ty::Code("OPTION_TYPES")),
    p("label_key", Ty::Str),
    nullable("help_key", Ty::Str),
    nullable("group", Ty::Str),
    nullable("icon", Ty::Str),
    nullable("token", Ty::Str),
    nullable("min", Ty::Num),
    nullable("max", Ty::Num),
    nullable("step", Ty::Num),
    nullable("format", Ty::Code("OPTION_FORMATS")),
    p("default", Ty::Json),
    list("choices", Ty::Shape("option_choice")),
    nullable("max_len", Ty::Int),
    nullable("max_items", Ty::Int),
];

/// An offered choice; drafts are left out.
const OPTION_CHOICE: &[Prop] = &[
    p("label", Ty::Str),
    p("value", Ty::Str),
    p("label_key", Ty::Str),
];

/// An unused invite (`GET /api/v1/invites`): never the code or its hash. `role` is a `Role`
/// code; an invite past `expires_at` is listed until revoked, so the admin can show it as
/// expired.
const INVITE: &[Prop] = &[
    p("id", Ty::Int),
    p("role", Ty::Str),
    p("created_by", Ty::Int),
    p("created_at", Ty::Int),
    p("expires_at", Ty::Int),
];

/// `POST /api/v1/invites`: the invite plus its code, in this answer only (only its hash is
/// stored). The admin turns it into the `/admin/invite?code=` link.
const INVITE_CREATED: &[Prop] = &[p("code", Ty::Str)];

const INVITE_LIST: &[Prop] = &[list("invites", Ty::Shape("invite"))];

const CONFLICT: &[Prop] = &[
    p("error", Ty::Str),
    p("field", Ty::Str),
    p("version", Ty::Int),
];

const LOG_FIELD: &[Prop] = &[p("key", Ty::Str), p("value", Ty::Str)];
const LOG_ENTRY: &[Prop] = &[
    p("id", Ty::Int),
    p("at", Ty::Int),
    p("request_id", Ty::Str),
    p("kind", Ty::Code("LOG_KINDS")),
    p("level", Ty::Code("LOG_LEVELS")),
    nullable("actor_id", Ty::Int),
    nullable("actor_name", Ty::Str),
    nullable("error_code", Ty::Code("ERROR_CODES")),
    p("subject", Ty::Str),
    list("fields", Ty::Shape("log_field")),
];
const LOG_PAGE: &[Prop] = &[
    list("entries", Ty::Shape("log_entry")),
    nullable("next_cursor", Ty::Str),
];

/// `GET /api/v1/stats` and `/stats/posts/{id}` (docs/ARCHITECTURE.md, Analytics). Totals add the
/// days' figures: `visitors` is the sum of each day's distinct readers (a reader back on
/// another day counts again); `engaged_ms_median` the views-weighted median of the days'
/// medians, null when no day has one.
const STATS_TOTALS: &[Prop] = &[
    p("visitors", Ty::Int),
    p("views", Ty::Int),
    p("depth_views", Ty::Int),
    p("reached_25", Ty::Int),
    p("reached_50", Ty::Int),
    p("reached_75", Ty::Int),
    p("reached_100", Ty::Int),
    nullable("engaged_ms_median", Ty::Int),
];
/// `final`: the day is over and its visitors exact; false for today's estimate and for a day
/// with no numbers yet (listed in `pending_days`).
const STATS_DAY: &[Prop] = &[
    p("day", Ty::Str),
    p("visitors", Ty::Int),
    p("views", Ty::Int),
    p("final", Ty::Bool),
];
const STATS_POST_ROW: &[Prop] = &[
    p("id", Ty::Int),
    nullable("title", Ty::Str),
    p("views", Ty::Int),
    p("visitors", Ty::Int),
    p("depth_views", Ty::Int),
    p("reached_100", Ty::Int),
];
/// `visitors` is null for the `(other)` key: its readers cannot be told apart.
const STATS_BUCKET: &[Prop] = &[
    p("key", Ty::Str),
    p("views", Ty::Int),
    nullable("visitors", Ty::Int),
];
/// A feed reader: `subscribers` is the largest count it claimed on any day of the range.
const STATS_FEED: &[Prop] = &[
    p("key", Ty::Str),
    p("fetches", Ty::Int),
    p("subscribers", Ty::Int),
];
const STATS_BREAKDOWNS: &[Prop] = &[
    list("channel", Ty::Shape("stats_bucket")),
    list("ref", Ty::Shape("stats_bucket")),
    list("utm_source", Ty::Shape("stats_bucket")),
    list("utm_medium", Ty::Shape("stats_bucket")),
    list("utm_campaign", Ty::Shape("stats_bucket")),
    list("country", Ty::Shape("stats_bucket")),
    list("device", Ty::Shape("stats_bucket")),
    list("os", Ty::Shape("stats_bucket")),
    list("browser", Ty::Shape("stats_bucket")),
    list("lang", Ty::Shape("stats_bucket")),
    list("search", Ty::Shape("stats_bucket")),
    list("search_zero", Ty::Shape("stats_bucket")),
    list("feed", Ty::Shape("stats_feed")),
];
const STATS_POST_BREAKDOWNS: &[Prop] = &[
    list("channel", Ty::Shape("stats_bucket")),
    list("ref", Ty::Shape("stats_bucket")),
    list("country", Ty::Shape("stats_bucket")),
    list("device", Ty::Shape("stats_bucket")),
];
const STATS_LIVE: &[Prop] = &[p("visitors_5m", Ty::Int)];
/// `live`: only when `to` is today and the stats are connected. `approximate`: Analytics Engine
/// sampled some day or the live count. `estimate`: today is in the range (its visitors are an
/// estimate). `pending_days`: finished days the nightly run will still add; `unrecorded_days`:
/// older ones it never will; `prev_pending_days` and `prev_unrecorded_days` are the same two for the days before the range (`prev_from`..`prev_to`). A post row's `title` is null once the post is deleted. `error`:
/// `stats.token_rejected`, `stats.sql_failed` (Analytics Engine) or `stats.store_failed` (D1,
/// cache) when the live part failed.
const STATS_REPORT: &[Prop] = &[
    p("plugin_on", Ty::Bool),
    p("connected", Ty::Bool),
    p("from", Ty::Str),
    p("to", Ty::Str),
    p("prev_from", Ty::Str),
    p("prev_to", Ty::Str),
    p("totals", Ty::Shape("stats_totals")),
    p("prev_totals", Ty::Shape("stats_totals")),
    list("days", Ty::Shape("stats_day")),
    list("posts", Ty::Shape("stats_post_row")),
    p("breakdowns", Ty::Shape("stats_breakdowns")),
    nullable("live", Ty::Shape("stats_live")),
    p("approximate", Ty::Bool),
    p("estimate", Ty::Bool),
    list("pending_days", Ty::Str),
    list("unrecorded_days", Ty::Str),
    list("prev_pending_days", Ty::Str),
    list("prev_unrecorded_days", Ty::Str),
    nullable("error", Ty::Str),
];
const STATS_POST_REF: &[Prop] = &[p("id", Ty::Int), p("title", Ty::Str)];
/// `detail_since`: the first day `breakdowns` cover (they come from the 90-day dataset, so a
/// longer range is clipped); null when they were not read.
const STATS_POST_REPORT: &[Prop] = &[
    p("plugin_on", Ty::Bool),
    p("connected", Ty::Bool),
    p("from", Ty::Str),
    p("to", Ty::Str),
    p("prev_from", Ty::Str),
    p("prev_to", Ty::Str),
    p("post", Ty::Shape("stats_post_ref")),
    p("totals", Ty::Shape("stats_totals")),
    p("prev_totals", Ty::Shape("stats_totals")),
    list("days", Ty::Shape("stats_day")),
    p("breakdowns", Ty::Shape("stats_post_breakdowns")),
    nullable("detail_since", Ty::Str),
    p("approximate", Ty::Bool),
    p("estimate", Ty::Bool),
    list("pending_days", Ty::Str),
    list("unrecorded_days", Ty::Str),
    list("prev_pending_days", Ty::Str),
    list("prev_unrecorded_days", Ty::Str),
    nullable("error", Ty::Str),
];

/// `GET /api/v1/update` (docs/decisions/2026-12-07-update-js.md): what runs, what GitHub
/// offers and why it may not be installed. `blocked` and `error` are the updater's own codes
/// (the admin's `update/types.ts` lists them); `run` is the contract's Run, whose `detail`
/// keys depend on the step.
const UPDATE_STATUS: &[Prop] = &[
    p("running", Ty::Shape("update_running")),
    nullable("latest", Ty::Shape("update_latest")),
    p("available", Ty::Bool),
    nullable("blocked", Ty::Str),
    nullable("error", Ty::Str),
    nullable("min_from", Ty::Str),
    p("remember_token", Ty::Bool),
    nullable("batch_files", Ty::Int),
    nullable("run", Ty::Json),
];
const UPDATE_RUNNING: &[Prop] = &[p("version", Ty::Str), nullable("version_id", Ty::Str)];
/// `notes_html`: the release notes rendered by the blog's own Markdown renderer.
const UPDATE_LATEST: &[Prop] = &[
    p("version", Ty::Str),
    p("published_at", Ty::Int),
    p("url", Ty::Str),
    p("notes_html", Ty::Str),
];
/// `PUT /api/v1/update/token`.
const UPDATE_TOKEN: &[Prop] = &[p("remember_token", Ty::Bool)];

pub const SHAPES: &[Shape] = &[
    Shape {
        name: "post_summary",
        extends: None,
        props: SUMMARY,
    },
    Shape {
        name: "post",
        extends: Some("post_summary"),
        props: FULL,
    },
    Shape {
        name: "post_saved",
        extends: Some("post_summary"),
        props: FULL,
    },
    Shape {
        name: "post_row",
        extends: Some("post_summary"),
        props: ROW,
    },
    Shape {
        name: "post_lang",
        extends: None,
        props: POST_LANG,
    },
    Shape {
        name: "post_read",
        extends: Some("post"),
        props: READ,
    },
    Shape {
        name: "post_translation",
        extends: None,
        props: POST_TRANSLATION,
    },
    Shape {
        name: "notice",
        extends: None,
        props: NOTICE,
    },
    Shape {
        name: "post_page",
        extends: None,
        props: PAGE,
    },
    Shape {
        name: "post_counts",
        extends: None,
        props: COUNTS,
    },
    Shape {
        name: "tag_top",
        extends: None,
        props: TAG_TOP,
    },
    Shape {
        name: "tag_use",
        extends: None,
        props: TAG_USE,
    },
    Shape {
        name: "taxon_usage",
        extends: None,
        props: TAXON_USAGE,
    },
    Shape {
        name: "comment",
        extends: None,
        props: COMMENT,
    },
    Shape {
        name: "comment_page",
        extends: None,
        props: COMMENT_PAGE,
    },
    Shape {
        name: "comment_queue_item",
        extends: None,
        props: COMMENT_QUEUE_ITEM,
    },
    Shape {
        name: "comment_queue_page",
        extends: None,
        props: COMMENT_QUEUE_PAGE,
    },
    Shape {
        name: "comment_counts",
        extends: None,
        props: COMMENT_COUNTS,
    },
    Shape {
        name: "upload_usage",
        extends: None,
        props: UPLOAD_USAGE,
    },
    Shape {
        name: "media_upload",
        extends: None,
        props: MEDIA_UPLOAD,
    },
    Shape {
        name: "media_clean_stage",
        extends: None,
        props: MEDIA_CLEAN_STAGE,
    },
    Shape {
        name: "media_clean_commit",
        extends: None,
        props: MEDIA_CLEAN_COMMIT,
    },
    Shape {
        name: "media_clean_discard",
        extends: None,
        props: MEDIA_CLEAN_DISCARD,
    },
    Shape {
        name: "media_clean_trash",
        extends: None,
        props: MEDIA_CLEAN_TRASH,
    },
    Shape {
        name: "media_clean_status",
        extends: None,
        props: MEDIA_CLEAN_STATUS,
    },
    Shape {
        name: "webhook",
        extends: None,
        props: WEBHOOK,
    },
    Shape {
        name: "webhook_created",
        extends: Some("webhook"),
        props: WEBHOOK_CREATED,
    },
    Shape {
        name: "webhook_delivery",
        extends: None,
        props: WEBHOOK_DELIVERY,
    },
    Shape {
        name: "webhook_item",
        extends: Some("webhook"),
        props: WEBHOOK_ITEM,
    },
    Shape {
        name: "webhook_list",
        extends: None,
        props: WEBHOOK_LIST,
    },
    Shape {
        name: "user",
        extends: None,
        props: USER,
    },
    Shape {
        name: "user_page",
        extends: None,
        props: USER_PAGE,
    },
    Shape {
        name: "log_field",
        extends: None,
        props: LOG_FIELD,
    },
    Shape {
        name: "log_entry",
        extends: None,
        props: LOG_ENTRY,
    },
    Shape {
        name: "log_page",
        extends: None,
        props: LOG_PAGE,
    },
    Shape {
        name: "stats_totals",
        extends: None,
        props: STATS_TOTALS,
    },
    Shape {
        name: "stats_day",
        extends: None,
        props: STATS_DAY,
    },
    Shape {
        name: "stats_post_row",
        extends: None,
        props: STATS_POST_ROW,
    },
    Shape {
        name: "stats_bucket",
        extends: None,
        props: STATS_BUCKET,
    },
    Shape {
        name: "stats_feed",
        extends: None,
        props: STATS_FEED,
    },
    Shape {
        name: "stats_breakdowns",
        extends: None,
        props: STATS_BREAKDOWNS,
    },
    Shape {
        name: "stats_post_breakdowns",
        extends: None,
        props: STATS_POST_BREAKDOWNS,
    },
    Shape {
        name: "stats_live",
        extends: None,
        props: STATS_LIVE,
    },
    Shape {
        name: "stats_report",
        extends: None,
        props: STATS_REPORT,
    },
    Shape {
        name: "stats_post_ref",
        extends: None,
        props: STATS_POST_REF,
    },
    Shape {
        name: "stats_post_report",
        extends: None,
        props: STATS_POST_REPORT,
    },
    Shape {
        name: "invite",
        extends: None,
        props: INVITE,
    },
    Shape {
        name: "invite_created",
        extends: Some("invite"),
        props: INVITE_CREATED,
    },
    Shape {
        name: "invite_list",
        extends: None,
        props: INVITE_LIST,
    },
    Shape {
        name: "conflict",
        extends: None,
        props: CONFLICT,
    },
    Shape {
        name: "timezone_list",
        extends: None,
        props: TIMEZONE_LIST,
    },
    Shape {
        name: "theme_list",
        extends: None,
        props: THEME_LIST,
    },
    Shape {
        name: "theme_info",
        extends: None,
        props: THEME_INFO,
    },
    Shape {
        name: "plugin_list",
        extends: None,
        props: PLUGIN_LIST,
    },
    Shape {
        name: "plugin_info",
        extends: None,
        props: PLUGIN_INFO,
    },
    Shape {
        name: "option_declarations",
        extends: None,
        props: DECLARATIONS,
    },
    Shape {
        name: "option_group",
        extends: None,
        props: OPTION_GROUP,
    },
    Shape {
        name: "option_declaration",
        extends: None,
        props: OPTION_DECLARATION,
    },
    Shape {
        name: "option_choice",
        extends: None,
        props: OPTION_CHOICE,
    },
    Shape {
        name: "update_status",
        extends: None,
        props: UPDATE_STATUS,
    },
    Shape {
        name: "update_running",
        extends: None,
        props: UPDATE_RUNNING,
    },
    Shape {
        name: "update_latest",
        extends: None,
        props: UPDATE_LATEST,
    },
    Shape {
        name: "update_token",
        extends: None,
        props: UPDATE_TOKEN,
    },
];

#[must_use]
pub fn shape(name: &str) -> Option<&'static Shape> {
    SHAPES.iter().find(|s| s.name == name)
}

/// Every prop of a shape, inherited ones first.
#[must_use]
pub fn all_props(s: &Shape) -> Vec<Prop> {
    let mut out = s.extends.and_then(shape).map(all_props).unwrap_or_default();
    out.extend_from_slice(s.props);
    out
}

impl Prop {
    /// `string`, `integer`, `number`, `boolean`, `json` (any value), `code:<CONST>` or
    /// `shape:<name>`, then `[]` for a
    /// list, then `|null` for nullable.
    #[must_use]
    pub fn descriptor(&self) -> String {
        let mut d = match self.ty {
            Ty::Str => "string".to_owned(),
            Ty::Int => "integer".to_owned(),
            Ty::Num => "number".to_owned(),
            Ty::Bool => "boolean".to_owned(),
            Ty::Json => "json".to_owned(),
            Ty::Code(c) => format!("code:{c}"),
            Ty::Shape(s) => format!("shape:{s}"),
        };
        if self.list {
            d.push_str("[]");
        }
        if self.null {
            d.push_str("|null");
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ROUTES, RouteId};

    #[test]
    fn post_routes_answer_with_a_defined_shape() {
        for r in ROUTES {
            let is_post = format!("{:?}", r.id).starts_with("Post");
            if is_post || shape(r.response).is_some() {
                assert!(
                    r.response == "none" || shape(r.response).is_some(),
                    "{:?} answers `{}`, which has no shape",
                    r.id,
                    r.response
                );
            }
        }
        assert!(ROUTES.iter().any(|r| r.id == RouteId::PostList));
    }

    #[test]
    fn shapes_reference_only_known_names() {
        for s in SHAPES {
            assert!(s.extends.is_none_or(|e| shape(e).is_some()), "{}", s.name);
            for prop in all_props(s) {
                match prop.ty {
                    Ty::Code(c) => assert!(code_list(c).is_some(), "{}.{}", s.name, prop.name),
                    Ty::Shape(n) => assert!(shape(n).is_some(), "{}.{}", s.name, prop.name),
                    _ => {}
                }
            }
        }
    }
}
