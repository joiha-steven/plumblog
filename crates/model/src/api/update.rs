//! The admin updater's routes, spliced into `ROUTES` by `crate::api`.

use super::fields::{REAUTH, with_reauth};
use super::{Field, Method, Route, RouteId, SETTINGS, Type, opt, query, req, route};

/// The admin updater (decision 2026-12-07-admin-update): owner and session only, so a leaked
/// token can neither install a release nor read or store the Cloudflare token. `refresh`
/// asks GitHub again instead of the 15-minute copy.
pub(super) const UPDATE_STATUS_ROUTE: Route = Route {
    session_only: true,
    ..route(
        RouteId::UpdateStatus,
        Method::Get,
        "/api/v1/update",
        SETTINGS,
        &[query("refresh", Type::Bool)],
        200,
        "update_status",
    )
};

const TURNSTILE_FIELDS: [Field; 8] = with_reauth([opt("replace", Type::Bool)]);
const TOKEN_FIELDS: [Field; 9] =
    with_reauth([opt("token", Type::Str), req("remember", Type::Bool)]);

/// `remember: true` stores `token` as the Worker secret `CLOUDFLARE_TOKEN` (a new deployment
/// of the running version), then revokes the narrow tokens `blog` minted before (#908);
/// `false` deletes every stored token secret, with `token` or the stored one. Refused while
/// an update runs. Both need fresh re-authentication (`auth.reauth_required` without it). Answer:
/// `{"remember_token": bool, "old_tokens_kept": [..], "old_token_left": string|null}`.
pub(super) const UPDATE_TOKEN_ROUTE: Route = Route {
    session_only: true,
    ..route(
        RouteId::UpdateToken,
        Method::Put,
        "/api/v1/update/token",
        SETTINGS,
        &TOKEN_FIELDS,
        200,
        "update_token",
    )
};

/// The stored token as the owner may see it, after fresh re-authentication: masked (its first
/// and last 4 characters and its length), the permission groups Cloudflare lists for it, read
/// with the token itself, and which of `cloudflare::ONE_TOKEN_GROUPS` it has. A POST only
/// because the proof travels in the body; it writes nothing. Shape `update_token_view`.
pub(super) const UPDATE_TOKEN_VIEW_ROUTE: Route = Route {
    session_only: true,
    ..route(
        RouteId::UpdateTokenView,
        Method::Post,
        "/api/v1/update/token/view",
        SETTINGS,
        &REAUTH,
        200,
        "update_token_view",
    )
};

/// Sets up the bot check (#954) with the stored token: the Turnstile widget named after the
/// Worker, this blog's host on it, its secret as `TURNSTILE_SECRET`, then the setting
/// `turnstile_site_key`, last. Safe to repeat: what is already right is left alone. `replace`
/// gives up a stored site key that is no widget of the token's account
/// (`update.turnstile_elsewhere` without it). Never answers a key or secret. Needs fresh
/// re-authentication each time: with Turnstile on, an address gets 20 wrong passwords instead of 5.
pub(super) const UPDATE_TURNSTILE_ROUTE: Route = Route {
    session_only: true,
    ..route(
        RouteId::UpdateTurnstile,
        Method::Post,
        "/api/v1/update/turnstile",
        SETTINGS,
        &TURNSTILE_FIELDS,
        200,
        "update_turnstile",
    )
};

/// One step of an update per call: `action` is `start` (with `version`), `next`,
/// `rollback`, `cancel`, `dismiss` or `abandon` (no token); `token` unless one is remembered, never echoed or logged.
/// Answer: the run (at `health`, with `probe`: the path, header and value to call this
/// route's sibling below with). `cancel` only while D1 is untouched (`update.cannot_cancel`);
/// `rollback` needs a deployed canary (`update.cannot_rollback`). `seen`: at `health`, the
/// status and version the admin's probe got back, trusted only to fail the run.
pub(super) const UPDATE_RUN_ROUTE: Route = Route {
    session_only: true,
    ..route(
        RouteId::UpdateRun,
        Method::Post,
        "/api/v1/update/run",
        SETTINGS,
        &[
            req("action", Type::Str),
            opt("version", Type::Str),
            opt("token", Type::Str),
            opt("seen", Type::Json),
        ],
        200,
        "update_run",
    )
};

/// The health probe: the admin calls it with the run's `probe` override header, so it runs
/// on the new version at 0%. It records a proof (this version's id and the run's `nonce`)
/// only when it is that version and the run waits at `health`; `next` promotes on the
/// proof, never on the browser's word. Answer: `{"ok": true}`; else `update.probe_refused`.
pub(super) const UPDATE_PROBE_ROUTE: Route = Route {
    session_only: true,
    ..route(
        RouteId::UpdateProbe,
        Method::Post,
        "/api/v1/update/probe",
        SETTINGS,
        &[req("nonce", Type::Str)],
        200,
        "update_probe",
    )
};
