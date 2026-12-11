//! Comment moderation, commenter and webhook routes.

use super::super::{
    Access, BY_ID, COMMENT_QUEUE, ID, MODERATE, Method, Permission, Route, RouteId, SETTINGS, Type,
    opt, path, req, route,
};

pub(super) const ROUTES: &[Route] = &[
    // Every status, so spam and trash included: moderation data, not for a read token.
    route(
        RouteId::CommentList,
        Method::Get,
        "/api/v1/comments",
        Access::Require(Permission::ModerateComments),
        BY_ID,
        200,
        "comment_page",
    ),
    // The moderation queue: one status (`pending` when absent), oldest first, paged by
    // (created_at, id); each item names its post's title and public URL. `view=threads`: whole
    // threads (a thread appears on the page of its first comment with that status, root first,
    // replies after, every status shown, a hidden one as a stub), so a page never splits one.
    route(
        RouteId::CommentQueue,
        Method::Get,
        "/api/v1/comments/queue",
        MODERATE,
        COMMENT_QUEUE,
        200,
        "comment_queue_page",
    ),
    // Comments per status (the admin's pending badge).
    route(
        RouteId::CommentCounts,
        Method::Get,
        "/api/v1/comments/counts",
        MODERATE,
        &[],
        200,
        "comment_counts",
    ),
    // The author's answer to an approved comment, stored approved with the Author badge, under
    // the thread root. It answers on a closed post too: the owner may always reply.
    route(
        RouteId::CommentReply,
        Method::Post,
        "/api/v1/comments/{id}/reply",
        MODERATE,
        &[path("id"), req("body", Type::Str)],
        201,
        "comment_queue_item",
    ),
    // What the admin's Comments settings show as read-only facts: whether Turnstile is fully set
    // up (and the first missing piece) and the limits the Worker enforces, so no number is typed
    // into a locale file.
    route(
        RouteId::CommentSetup,
        Method::Get,
        "/api/v1/comments/setup",
        SETTINGS,
        &[],
        200,
        "comment_setup",
    ),
    // One browser behind comments: its trust state and how many of its comments wait.
    route(
        RouteId::CommenterShow,
        Method::Get,
        "/api/v1/commenters/{id}",
        MODERATE,
        ID,
        200,
        "commenter",
    ),
    // `status`: `new` (reset), `trusted` or `blocked`. With `bulk`, a block sends that browser's
    // pending comments to spam and a trust approves them (at most 500 per call); no other row.
    route(
        RouteId::CommenterSetStatus,
        Method::Put,
        "/api/v1/commenters/{id}/status",
        MODERATE,
        &[
            path("id"),
            req("status", Type::Str),
            opt("bulk", Type::Bool),
        ],
        200,
        "commenter_change",
    ),
    // `status`: `approved`, `spam` or `trashed`. Approving shows it on the post page at once.
    route(
        RouteId::CommentModerate,
        Method::Put,
        "/api/v1/comments/{id}/status",
        MODERATE,
        &[path("id"), req("status", Type::Str)],
        204,
        "none",
    ),
    // For good: replies to it go too.
    route(
        RouteId::CommentDelete,
        Method::Delete,
        "/api/v1/comments/{id}",
        MODERATE,
        ID,
        204,
        "none",
    ),
    // Never the signing secret.
    route(
        RouteId::WebhookList,
        Method::Get,
        "/api/v1/webhooks",
        SETTINGS,
        &[],
        200,
        "webhook_list",
    ),
    // `url`: https and a public host (as checked again before every send). `events`: a
    // non-empty array of webhook event codes. The answer holds the `whsec_` secret, once.
    route(
        RouteId::WebhookCreate,
        Method::Post,
        "/api/v1/webhooks",
        SETTINGS,
        &[req("url", Type::Str), req("events", Type::Json)],
        201,
        "webhook_created",
    ),
    route(
        RouteId::WebhookUpdate,
        Method::Patch,
        "/api/v1/webhooks/{id}",
        SETTINGS,
        &[path("id"), req("enabled", Type::Bool)],
        200,
        "webhook",
    ),
    // Its queued deliveries go too.
    route(
        RouteId::WebhookDelete,
        Method::Delete,
        "/api/v1/webhooks/{id}",
        SETTINGS,
        ID,
        204,
        "none",
    ),
    // A new `whsec_` secret, in the answer once; the old one stops working at once (no
    // overlap: a leaked secret must). Answer: the webhook as written, plus the secret.
    route(
        RouteId::WebhookRotateSecret,
        Method::Post,
        "/api/v1/webhooks/{id}/secret",
        SETTINGS,
        ID,
        200,
        "webhook_created",
    ),
];
