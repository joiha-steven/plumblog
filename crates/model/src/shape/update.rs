//! The update shapes, spliced into `SHAPES` by `crate::shape`.

use super::{Prop, Shape, Ty, list, nullable, p};

/// `GET /api/v1/update` (docs/decisions/2026-12-07-update-js.md): what runs, what GitHub
/// offers and why it may not be installed. `blocked` and `error` are the updater's own codes
/// (the admin's `update/types.ts` lists them); `run` is the contract's Run, whose `detail`
/// keys depend on the step.
const STATUS_PROPS: &[Prop] = &[
    p("running", Ty::Shape("update_running")),
    nullable("latest", Ty::Shape("update_latest")),
    p("available", Ty::Bool),
    nullable("blocked", Ty::Str),
    nullable("error", Ty::Str),
    nullable("min_from", Ty::Str),
    p("remember_token", Ty::Bool),
    nullable("batch_files", Ty::Int),
    nullable("run", Ty::Json),
    // The owner's switch (`api::ADMIN_UPDATES_SETTING`), added by the wasm after the module's answer.
    p("admin_updates", Ty::Bool),
    p("manual_check", Ty::Bool),
];
const RUNNING_PROPS: &[Prop] = &[p("version", Ty::Str), nullable("version_id", Ty::Str)];
/// `notes_html`: the release notes rendered by the blog's own Markdown renderer.
const LATEST_PROPS: &[Prop] = &[
    p("version", Ty::Str),
    p("published_at", Ty::Int),
    p("url", Ty::Str),
    p("notes_html", Ty::Str),
];
/// `PUT /api/v1/update/token`. `old_tokens_kept`: the narrow tokens from before #908
/// (`updater`, `stats`) a save could not revoke; their secrets stay until a save can.
/// `old_token_left`: the name of an old updater token this save did not revoke because `blog`
/// did not give it that name. `stats_stopped`: a forget left stats connected but with no token
/// to read with, so statistics stop until a token is saved again (always false on a save).
const TOKEN_PROPS: &[Prop] = &[
    p("remember_token", Ty::Bool),
    list("old_tokens_kept", Ty::Str),
    nullable("old_token_left", Ty::Str),
    p("stats_stopped", Ty::Bool),
];

/// `POST /api/v1/update/token/view`: the stored token masked (`token_start`, `token_end`: its
/// first and last 4 characters, never more; null when none is stored or it is shorter than 20,
/// then only `token_length` is said), the permission groups
/// Cloudflare lists for it (`permissions`, null when they could not be read, and
/// `permissions_unread` says why: `refused`, `inactive` or `unreachable`;
/// `list_needs_tokens_read` when it was `refused`), each group of `cloudflare::ONE_TOKEN_GROUPS`
/// with whether it is there, and the groups it has beyond them (`extra`). `lights_read_only`:
/// the lights come from read probes alone, and a read cannot tell Read from Edit.
const TOKEN_VIEW_PROPS: &[Prop] = &[
    p("stored", Ty::Bool),
    nullable("token_start", Ty::Str),
    nullable("token_end", Ty::Str),
    nullable("token_length", Ty::Int),
    Prop {
        name: "permissions",
        ty: Ty::Str,
        list: true,
        null: true,
    },
    nullable("permissions_unread", Ty::Str),
    p("list_needs_tokens_read", Ty::Bool),
    p("lights_read_only", Ty::Bool),
    list("needed", Ty::Shape("update_token_need")),
    list("extra", Ty::Str),
];
/// One needed group: `used` (stats and Turnstile only where the blog uses them), `probe` (its
/// read: `present`, `missing` on 401/403, `unknown` on anything else; null when not used or no
/// token) and `present` (the token's own list where readable, else the probe; null when unknown).
const TOKEN_NEED_PROPS: &[Prop] = &[
    p("group", Ty::Str),
    p("required", Ty::Bool),
    nullable("used", Ty::Bool),
    nullable("probe", Ty::Str),
    nullable("present", Ty::Bool),
];

/// `POST /api/v1/update/turnstile`: what this press changed (all false: nothing needed doing).
/// `secret_stored`: Cloudflare is deploying the Worker again, so the check works in a moment,
/// from another version than `version_id`, the one that took this press.
const TURNSTILE_PROPS: &[Prop] = &[
    p("widget_created", Ty::Bool),
    p("host_added", Ty::Bool),
    p("secret_stored", Ty::Bool),
    p("site_key_stored", Ty::Bool),
    nullable("version_id", Ty::Str),
];

pub(super) const STATUS: Shape = Shape {
    name: "update_status",
    extends: None,
    props: STATUS_PROPS,
};

pub(super) const RUNNING: Shape = Shape {
    name: "update_running",
    extends: None,
    props: RUNNING_PROPS,
};

pub(super) const LATEST: Shape = Shape {
    name: "update_latest",
    extends: None,
    props: LATEST_PROPS,
};

pub(super) const TOKEN: Shape = Shape {
    name: "update_token",
    extends: None,
    props: TOKEN_PROPS,
};

pub(super) const TOKEN_VIEW: Shape = Shape {
    name: "update_token_view",
    extends: None,
    props: TOKEN_VIEW_PROPS,
};

pub(super) const TOKEN_NEED: Shape = Shape {
    name: "update_token_need",
    extends: None,
    props: TOKEN_NEED_PROPS,
};

pub(super) const TURNSTILE: Shape = Shape {
    name: "update_turnstile",
    extends: None,
    props: TURNSTILE_PROPS,
};
