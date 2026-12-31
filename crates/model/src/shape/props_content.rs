//! Property lists of posts, comments, media and webhooks.

use super::{Prop, Ty, list, nullable, p};

pub(super) const SUMMARY: &[Prop] = &[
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

pub(super) const FULL: &[Prop] = &[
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
pub(super) const NOTICE: &[Prop] = &[p("code", Ty::Code("NOTICE_CODES")), list("ids", Ty::Int)];

/// One row of the list: the group's post plus every version of the group (any status), so the
/// list can show which languages exist and open one by id.
pub(super) const ROW: &[Prop] = &[list("langs", Ty::Shape("post_lang"))];

pub(super) const POST_LANG: &[Prop] = &[
    p("id", Ty::Int),
    p("lang", Ty::Str),
    p("status", Ty::Code("POST_STATUSES")),
];

/// `GET /api/v1/posts/{id}` adds every version of the post's group, itself included, any
/// status, by language.
pub(super) const READ: &[Prop] = &[list("translations", Ty::Shape("post_translation"))];

pub(super) const POST_TRANSLATION: &[Prop] = &[
    p("id", Ty::Int),
    p("lang", Ty::Str),
    p("title", Ty::Str),
    p("status", Ty::Code("POST_STATUSES")),
    p("slug", Ty::Str),
];

pub(super) const PAGE: &[Prop] = &[
    list("posts", Ty::Shape("post_row")),
    nullable("next_cursor", Ty::Str),
    nullable("counts", Ty::Shape("post_counts")),
];

/// Posts per status; every key is always there. Each count stops at `cap`: a count equal
/// to it means that many or more.
pub(super) const COUNTS: &[Prop] = &[
    p("draft", Ty::Int),
    p("scheduled", Ty::Int),
    p("published", Ty::Int),
    p("trashed", Ty::Int),
    p("cap", Ty::Int),
];

/// The most used tags (`GET /api/v1/tags/top`) and whether the site has other tags.
pub(super) const TAG_TOP: &[Prop] = &[list("tags", Ty::Shape("tag_use")), p("more", Ty::Bool)];

/// A tag and its posts (kind post, not trashed); `capped`: `posts` is a lower bound.
pub(super) const TAG_USE: &[Prop] = &[
    p("id", Ty::Int),
    p("slug", Ty::Str),
    p("name", Ty::Str),
    p("section", Ty::Bool),
    nullable("section_order", Ty::Int),
    p("posts", Ty::Int),
    p("capped", Ty::Bool),
];

/// How many posts (kind post, not trashed) carry a tag or are in a series, exactly
/// (`GET /api/v1/tags/{id}/usage`, `/series/{id}/usage`).
pub(super) const TAXON_USAGE: &[Prop] = &[p("posts", Ty::Int)];

/// Every comment, any status (`GET /api/v1/comments`, for export).
pub(super) const COMMENT: &[Prop] = &[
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

pub(super) const COMMENT_PAGE: &[Prop] = &[
    list("comments", Ty::Shape("comment")),
    nullable("next_cursor", Ty::Str),
];

/// A comment in the moderation queue (`GET /api/v1/comments/queue`): what a moderator needs
/// to decide, with its post for context. `body_html` is the sanitized rendering readers see.
pub(super) const COMMENT_QUEUE_ITEM: &[Prop] = &[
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
    // The browser that wrote it (`null` for the old kind); `GET /api/v1/commenters/{id}` says more.
    nullable("commenter_id", Ty::Int),
    // The thread root this one answers, and the comment it answers; `null` for a root.
    nullable("parent_id", Ty::Int),
    nullable("reply_to_id", Ty::Int),
    // Written by the owner or a writer (the "Author" badge), and edited by its author.
    p("author", Ty::Bool),
    p("edited", Ty::Bool),
    // The threads view shows a spam or trashed comment of another status as a stub: no body.
    p("hidden", Ty::Bool),
    // On a thread's root: the thread has more replies than the page returned.
    p("thread_more", Ty::Bool),
];

/// `GET /api/v1/comments/setup`: `turnstile` is `ready`, or the first missing piece (`site_key`,
/// `secret`, `origin`), as the version `version_id` runs it; `token_stored` and `admin_updates`
/// say whether `POST /api/v1/update/turnstile` can set it up, `deployed_by_cli` whether `blog setup` can; `mail` is the owner digest's state word and `mail_last_sent` when it last
/// went out (ms, 0 never); `replies` is the readers' reply subscriptions' word (`anonymity`,
/// `plan`, `address`, `binding`: what stands in the way; else `off` or `on`); the limits are the
/// ones the Worker enforces.
pub(super) const COMMENT_SETUP: &[Prop] = &[
    p("turnstile", Ty::Str),
    p("token_stored", Ty::Bool),
    p("admin_updates", Ty::Bool),
    nullable("version_id", Ty::Str),
    p("deployed_by_cli", Ty::Bool),
    p("mail", Ty::Str),
    p("mail_last_sent", Ty::Int),
    p("replies", Ty::Str),
    p("edit_minutes", Ty::Int),
    p("rate_count", Ty::Int),
    p("rate_minutes", Ty::Int),
];

/// A browser that comments (`GET /api/v1/commenters/{id}`): its trust state and how many of its
/// comments wait. `pending` counts up to `bulk_max + 1`, so more than `bulk_max` means "more than
/// one move takes".
pub(super) const COMMENTER: &[Prop] = &[
    p("id", Ty::Int),
    p("status", Ty::Code("COMMENTER_STATUSES")),
    p("created_at", Ty::Int),
    p("pending", Ty::Int),
    p("bulk_max", Ty::Int),
];

/// The answer to `PUT /api/v1/commenters/{id}/status`: the browser now, how many pending
/// comments moved with it, and how many are still pending.
pub(super) const COMMENTER_CHANGE: &[Prop] = &[
    p("id", Ty::Int),
    p("status", Ty::Code("COMMENTER_STATUSES")),
    p("moved", Ty::Int),
    p("pending", Ty::Int),
    p("bulk_max", Ty::Int),
];

pub(super) const COMMENT_QUEUE_PAGE: &[Prop] = &[
    list("comments", Ty::Shape("comment_queue_item")),
    nullable("next_cursor", Ty::Str),
];

/// Comments per status; every key is always there.
pub(super) const COMMENT_COUNTS: &[Prop] = &[
    p("pending", Ty::Int),
    p("approved", Ty::Int),
    p("spam", Ty::Int),
    p("trashed", Ty::Int),
    p("cap", Ty::Int),
];

/// Today's upload cap and use (UTC day); `resets_at` is the next 00:00 UTC in ms.
pub(super) const UPLOAD_USAGE: &[Prop] = &[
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
pub(super) const MEDIA_UPLOAD: &[Prop] = &[
    p("id", Ty::Int),
    p("bytes", Ty::Int),
    p("part_bytes", Ty::Int),
    p("parts", Ty::Int),
    list("done", Ty::Int),
    nullable("media", Ty::Int),
    p("expires_at", Ty::Int),
];

/// Images not yet cleaned (`GET /api/v1/media/uncleaned`).
pub(super) const MEDIA_UNCLEANED: &[Prop] = &[p("left", Ty::Int)];

/// A webhook as `GET /api/v1/webhooks` answers it: never its signing secret.
pub(super) const WEBHOOK: &[Prop] = &[
    p("id", Ty::Int),
    p("url", Ty::Str),
    list("events", Ty::Code("WEBHOOK_EVENTS")),
    p("enabled", Ty::Bool),
    p("created_at", Ty::Int),
];

/// `POST /api/v1/webhooks`: the webhook plus its `whsec_` signing secret, in this answer
/// only (it is stored sealed and never shown again).
pub(super) const WEBHOOK_CREATED: &[Prop] = &[p("secret", Ty::Str)];

/// A webhook's newest delivery, without its payload. `event` is the stored code (a row from a
/// newer version may hold one this admin does not know). `error` is a failure code of the
/// sender (`redirect`, `status`, `timeout`, `network`, ...), `status` the HTTP status if one
/// came back. `created_at` is when it was queued.
pub(super) const WEBHOOK_DELIVERY: &[Prop] = &[
    p("event", Ty::Str),
    p("created_at", Ty::Int),
    p("state", Ty::Code("DELIVERY_STATES")),
    p("attempts", Ty::Int),
    nullable("status", Ty::Int),
    nullable("error", Ty::Str),
];

/// A webhook in the list: the webhook plus its newest delivery, `null` before the first.
pub(super) const WEBHOOK_ITEM: &[Prop] =
    &[nullable("last_delivery", Ty::Shape("webhook_delivery"))];

pub(super) const WEBHOOK_LIST: &[Prop] = &[list("webhooks", Ty::Shape("webhook_item"))];
