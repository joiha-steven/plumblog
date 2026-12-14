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
/// did not give it that name.
const TOKEN_PROPS: &[Prop] = &[
    p("remember_token", Ty::Bool),
    list("old_tokens_kept", Ty::Str),
    nullable("old_token_left", Ty::Str),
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
