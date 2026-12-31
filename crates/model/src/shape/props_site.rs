//! Property lists of users, themes, plugins, options, invites and the system log.

use super::{Prop, Ty, list, nullable, p};

/// A user as `GET /api/v1/users` answers it: never the password hash, sessions, passkeys or
/// tokens. `role` is a `Role` code (`ROLES` in the TS), which is emitted from the enum, not
/// from a code list here.
pub(super) const USER: &[Prop] = &[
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

pub(super) const USER_PAGE: &[Prop] = &[
    list("users", Ty::Shape("user")),
    nullable("next_cursor", Ty::Str),
];

/// `GET /api/v1/timezones`: every canonical IANA name `site_timezone` accepts, sorted; `resolved` is
/// the canonical name of `?resolve=` (an alias such as `Asia/Saigon` or a name already canonical),
/// null for none or an unknown name.
pub(super) const TIMEZONE_LIST: &[Prop] =
    &[list("timezones", Ty::Str), nullable("resolved", Ty::Str)];

/// `GET /api/v1/themes`: the embedded default and the pushed theme, if one is bound.
pub(super) const THEME_LIST: &[Prop] = &[list("themes", Ty::Shape("theme_info"))];

/// `available` is false only for a pushed theme that did not load (the default renders).
pub(super) const THEME_INFO: &[Prop] = &[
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
pub(super) const PLUGIN_LIST: &[Prop] = &[list("plugins", Ty::Shape("plugin_info"))];

/// `available` is false for a stored state whose plugin is no longer bundled; its version,
/// description and author are then null. `enabled` is false and `updated_at` null for a
/// bundled plugin that was never switched. `uploaded` is true for a plugin that came as a
/// package, so whoever switches it on can be told it is someone else's code.
pub(super) const PLUGIN_INFO: &[Prop] = &[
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
    p("uploaded", Ty::Bool),
    // Worker bindings its plugin.toml `requires` that the deployment lacks; any: not active.
    list("missing", Ty::Str),
    // Its server part, for a plugin that has one.
    nullable("server", Ty::Shape("plugin_server")),
];

/// What a plugin's server part would do, as the owner is told before and after install: the
/// events and permissions this core knows, its outside `hosts`, and the Cloudflare `plan`.
pub(super) const PLUGIN_SERVER_FACTS: &[Prop] = &[
    list("events", Ty::Str),
    list("hosts", Ty::Str),
    list("permissions", Ty::Str),
    p("plan", Ty::Str),
];

/// [`PLUGIN_SERVER_FACTS`] plus what the list knows of this blog: the browser part's hosts, why
/// it is `locked` (`plan`), why the part cannot run (`api`, `invalid`), and `first`: the blog
/// runs no background part yet.
pub(super) const PLUGIN_SERVER: &[Prop] = &[
    list("browser_hosts", Ty::Str),
    nullable("locked", Ty::Str),
    nullable("problem", Ty::Str),
    p("first", Ty::Bool),
];

/// A theme's or plugin's option declarations, serialised from `plumblog_render`'s own types
/// (`Schema::declarations`), with text in `lang`.
pub(super) const DECLARATIONS: &[Prop] = &[
    p("name", Ty::Str),
    nullable("version", Ty::Str),
    p("lang", Ty::Str),
    list("groups", Ty::Shape("option_group")),
    list("options", Ty::Shape("option_declaration")),
];

pub(super) const OPTION_GROUP: &[Prop] = &[
    p("key", Ty::Str),
    p("label", Ty::Str),
    nullable("help", Ty::Str),
    p("label_key", Ty::Str),
    nullable("help_key", Ty::Str),
    nullable("icon", Ty::Str),
];

/// Limits are the ones the write check applies (`max_len`, `max_items` filled in when the
/// declaration leaves them out); `null` where the type has none.
pub(super) const OPTION_DECLARATION: &[Prop] = &[
    p("key", Ty::Str),
    p("label", Ty::Str),
    nullable("help", Ty::Str),
    p("type", Ty::Code("OPTION_TYPES")),
    p("label_key", Ty::Str),
    nullable("help_key", Ty::Str),
    nullable("group", Ty::Str),
    nullable("icon", Ty::Str),
    nullable("token", Ty::Str),
    Prop {
        name: "was",
        ty: Ty::Str,
        list: true,
        null: true,
    },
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
pub(super) const OPTION_CHOICE: &[Prop] = &[
    p("label", Ty::Str),
    p("value", Ty::Str),
    p("label_key", Ty::Str),
];

/// An unused invite (`GET /api/v1/invites`): never the code or its hash. `role` is a `Role`
/// code; an invite past `expires_at` is listed until revoked, so the admin can show it as
/// expired.
pub(super) const INVITE: &[Prop] = &[
    p("id", Ty::Int),
    p("role", Ty::Str),
    p("created_by", Ty::Int),
    p("created_at", Ty::Int),
    p("expires_at", Ty::Int),
];

/// `POST /api/v1/invites`: the invite plus its code, in this answer only (only its hash is
/// stored). The admin turns it into the `/admin/invite?code=` link.
pub(super) const INVITE_CREATED: &[Prop] = &[p("code", Ty::Str)];

pub(super) const INVITE_LIST: &[Prop] = &[list("invites", Ty::Shape("invite"))];

pub(super) const CONFLICT: &[Prop] = &[
    p("error", Ty::Str),
    p("field", Ty::Str),
    p("version", Ty::Int),
];

pub(super) const LOG_FIELD: &[Prop] = &[p("key", Ty::Str), p("value", Ty::Str)];
pub(super) const LOG_ENTRY: &[Prop] = &[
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
pub(super) const LOG_PAGE: &[Prop] = &[
    list("entries", Ty::Shape("log_entry")),
    nullable("next_cursor", Ty::Str),
];
