//! Shared field lists, access shorthands and the `route` builder the table's rows use.

use super::{
    Access, Body, Field, MAX_BODY, Method, Permission, Route, RouteId, Type, opt, path, path_name,
    query, query_req, req,
};

/// `{name}` may be `_active` on the two theme read routes: the theme that renders (never a real
/// name: those start with a letter). The router serves it through `{name}`; writes refuse it.
pub(super) const ACTIVE_THEME_NOTE: &str = "`{name}` may be `_active`: the theme that renders now (read only; PUT and DELETE refuse it, 400 `input.invalid`)";

/// Search on the posts list (decision 2026-12-03-admin-post-search): what the table cannot say.
pub(super) const POST_LIST_NOTE: &str = "`q` (1-100 characters) searches title and body of every status, drafts and trash included, with the other filters and the same order and paging: each word (at most eight; accents and case ignored) must start a word of the post. Punctuation and search operators are plain text, and `q` without a letter or digit matches nothing. A word of one or two letters starts so many words that it is slow on a large site (near a second at 15,000 posts): send three or more where you can. `counts` ignore `q`. Outside the trash a translation group is one row (its version with the smallest id that passes the filters), `langs` lists every version of the group (`id`, `lang`, `status`), and the `counts` of the live statuses count rows as shown; the trash lists and counts every version, each restorable on its own";

/// The language rules of a post save (decision 2026-12-01-multilang-switch, "Off: writing
/// posts"): what an AI client must know before it picks `lang`.
pub(super) const POST_CREATE_NOTE: &str = "`lang` is optional: without it the post is in the site's main language (`site_lang`). Any `lang` is allowed while `multilang` is off too: a translation (`translation_of`) is read at `/<lang>/<slug>` and keeps its own slug, while a post that is its group's own (no other live version in the main language or with a smaller id) is served at `/<slug>`, so publishing one at a `/<slug>` another listed post or page already has is refused with 409 `store.conflict`, `field` `slug` and the other post's `post_id`. A translation takes the `kind` of its translation group's first row (a translation of a page is a page): leave `kind` out; another one is refused with 400 `field` `kind`, and 409 `field` `translation_of` means the group just changed kind: send it again. A group has one version per language: a second one in the same `lang` is refused with 409 `store.conflict`, `field` `lang` and the existing version's `post_id`. `markdown` holds at most 163,840 bytes of UTF-8 text once decoded (413 `api.body_too_large`, `field` `markdown`, with `max_bytes` and `bytes`); the request may be up to three times that, so JSON with escaped letters (`\\u1ea1`) fits, and a request over that is 413 `api.body_too_large` unread.";

pub(super) const POST_UPDATE_NOTE: &str = "Without `lang` the post keeps its language. Any `lang` is allowed while `multilang` is off; publishing, or changing the slug, language or kind of a live post, so that it is its group's own post at a `/<slug>` another listed post or page has is refused with 409 `store.conflict`, `field` `slug` and the other post's `post_id`; moving it to a `lang` its group already has is refused with 409 `store.conflict`, `field` `lang` and that version's `post_id`. Changing `kind` changes the whole translation group in the same write (every other version, drafts and trashed ones too), and the answer says how many as `translations_changed`. `markdown` holds at most 163,840 bytes of UTF-8 text once decoded (413 `api.body_too_large`, `field` `markdown`, with `max_bytes` and `bytes`); the request may be up to three times that, so JSON with escaped letters (`\\u1ea1`) fits, and a request over that is 413 `api.body_too_large` unread.";

pub(super) const TAG_UPDATE_NOTE: &str = "`section` needs `settings.manage` (sections are site-wide navigation like the menu): a body carrying it from a role without it is 403 `auth.forbidden` and nothing is written. The call is all or nothing: flagging the 13th section is 409 `section.limit_reached` and a `name` or `slug` in the same body is not applied.";

pub(super) const ICON_PUT_NOTE: &str = "`{size}` is 180, 192 or 512; the body is a PNG (`Content-Type: image/png`) of exactly that many pixels square; `hash` is the `hash` of `GET /api/v1/site/icons` the PNG was drawn from. A re-upload replaces the size; the reader links it only while `hash` is current";

pub(super) const MEDIA_UNCLEANED_NOTE: &str = "How many images `blog media clean` has not cleaned yet, as `left`. Only while anonymity mode is on (409 `media.anonymity_off` otherwise). Files and videos are never counted: their metadata cannot be removed.";

pub(super) const MEDIA_UPLOAD_START_NOTE: &str = "For a file over the single upload's cap (`POST /api/v1/media` takes up to 20 MiB; `bytes` at or under it is 400 `input.invalid`). `bytes` is the exact file size, at most `file_max_bytes` of `GET /api/v1/media/usage` (else 413 `api.body_too_large` with `limit_bytes`); the whole size counts against the daily upload cap now (429 `media.daily_quota`). Refused while anonymity mode is on (409 `media.anonymity_files`) and for a type with a lower cap of its own (text). A picture over 20 MiB is stored as `application/octet-stream`, a file with no sizes; video keeps its type. Location is always removed from pictures and the Worker cannot read a file this large, so a picture goes in parts only from the admin in a signed-in browser, which removes location before splitting and says `scrubbed: true`: a token gets 403 `auth.forbidden`, a session without the flag 400 `input.invalid` (field `scrubbed`). Other types take no flag. Send `parts` parts of `part_bytes` each (the last one the rest) to the part route, then complete. An upload not completed within 24 hours (`expires_at`) is aborted";
pub(super) const MEDIA_UPLOAD_PART_NOTE: &str = "The raw bytes of part `n` (1 to `parts`); `Content-Length` must be exactly `part_bytes`, or the rest for the last part, else 400 `input.invalid` before the body is read. Sending a part again replaces it. Refused with 409 `media.anonymity_files` (the upload aborted) once anonymity mode is on, and 404 after `expires_at`. Answers the upload: `done` lists the parts stored";
pub(super) const MEDIA_UPLOAD_COMPLETE_NOTE: &str = "Every part must be stored, else 409 `store.conflict` with `missing`, a list of [first, last] ranges of part numbers. Checks the size and sniffs the type from the file's first and last 64 KiB: bytes that are not the declared type delete the upload and are 415 `media.type_refused`. Calling it again answers the same item with 200. Anonymity mode turned on since the start aborts the upload (409 `media.anonymity_files`); past `expires_at` it is 404";
pub(super) const MEDIA_UPLOAD_ABORT_NOTE: &str = "Deletes the upload and its stored parts; the reserved bytes of parts never sent are given back to today's cap. A completed upload's item is kept";

pub(super) const WRITE: Access = Access::Require(Permission::WritePost);
pub(super) const PUBLISH_OR_ANY: &[Permission] =
    &[Permission::PublishPost, Permission::EditAnyPost];
pub(super) const DELETE_ANY: &[Permission] = &[Permission::DeleteAnyPost];

pub(super) const MEDIA_UPLOAD_START: &[Field] = &[
    req("mime", Type::Str),
    req("name", Type::Str),
    opt("alt", Type::Str),
    req("bytes", Type::Int),
    // A picture: the admin removed its location in the browser (see the start note).
    opt("scrubbed", Type::Bool),
];

pub(super) const POST_FILTERS: &[Field] = &[
    query("kind", Type::Str),
    query("status", Type::Str),
    query("lang", Type::Str),
    query("tag", Type::Int),
    query("series", Type::Int),
    query("author", Type::Int),
    // Words matched in title and body (the reader's search index), with the other filters.
    query("q", Type::Str),
    query("order", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];

pub(super) const PAGE_FILTERS: &[Field] = &[query("cursor", Type::Str), query("limit", Type::Int)];

/// Tag and series lists: `sort` is `name` (default) or `posts` (most used first, offset cursor).
pub(super) const TAXON_LIST_FILTERS: &[Field] = &[
    query("sort", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];

pub(super) const POST_CREATE: &[Field] = &[
    opt("lang", Type::Str),
    req("slug", Type::Str),
    req("title", Type::Str),
    req("markdown", Type::Str),
    opt("kind", Type::Str),
    opt("status", Type::Str),
    opt("published_at", Type::IntOrNull),
    opt("excerpt", Type::Str),
    opt("pinned", Type::Bool),
    opt("comments_enabled", Type::Bool),
    opt("cover_media_id", Type::IntOrNull),
    opt("series_id", Type::IntOrNull),
    opt("series_position", Type::IntOrNull),
    opt("word_goal", Type::IntOrNull),
    opt("tags", Type::IntList),
    opt("translation_of", Type::Int),
    opt("client_id", Type::Str),
];

pub(super) const POST_UPDATE: &[Field] = &[
    path("id"),
    req("expected_version", Type::Int),
    opt("lang", Type::Str),
    opt("slug", Type::Str),
    opt("title", Type::Str),
    opt("markdown", Type::Str),
    opt("kind", Type::Str),
    opt("status", Type::Str),
    opt("published_at", Type::IntOrNull),
    opt("excerpt", Type::Str),
    opt("pinned", Type::Bool),
    opt("comments_enabled", Type::Bool),
    opt("cover_media_id", Type::IntOrNull),
    opt("series_id", Type::IntOrNull),
    opt("series_position", Type::IntOrNull),
    opt("word_goal", Type::IntOrNull),
    opt("tags", Type::IntList),
];

pub(super) const ID: &[Field] = &[path("id")];
pub(super) const MERGE: &[Field] = &[path("id"), req("into", Type::Int)];

pub(super) const MEDIA: Access = Access::Require(Permission::UploadMedia);
pub(super) const SETTINGS: Access = Access::Require(Permission::ManageSettings);
pub(super) const THEMES: Access = Access::Require(Permission::ManageThemes);
pub(super) const PLUGINS: Access = Access::Require(Permission::ManagePlugins);

pub(super) const MEDIA_FILTERS: &[Field] = &[
    query("missing_alt", Type::Bool),
    query("unused", Type::Bool),
    query("missing_sizes", Type::Bool),
    query("kind", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];
pub(super) const MEDIA_UPLOAD: &[Field] = &[
    query_req("name", Type::Str),
    query_req("mime", Type::Str),
    // Pictures only (required then, refused when 0 or off the header); a file or video has none.
    query("width", Type::Int),
    query("height", Type::Int),
    query("alt", Type::Str),
    query("sha256", Type::Str),
    // `true`: the body was scrubbed in the browser; the Worker streams it to R2 unread (`sha256`
    // then required). Browser session only, never with anonymity mode on.
    query("scrubbed", Type::Bool),
];
/// One size the admin encoder made (issue #13). `sha256` is required: R2 verifies it, and a
/// repeat of the same (mime, width) is told apart from a different encoding by it.
pub(super) const MEDIA_VARIANT: &[Field] = &[
    path("id"),
    query_req("mime", Type::Str),
    query_req("width", Type::Int),
    query_req("height", Type::Int),
    query_req("sha256", Type::Str),
];
pub(super) const MODERATE: Access = Access::Require(Permission::ModerateComments);
pub(super) const COMMENT_QUEUE: &[Field] = &[
    query("status", Type::Str),
    query("view", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];
/// An id-ordered listing: `cursor` is the last id of the previous page.
pub(super) const BY_ID: &[Field] = &[query("cursor", Type::Str), query("limit", Type::Int)];
pub(super) const LOG: &[Field] = &[
    query("kind", Type::Str),
    query("level", Type::Str),
    query("code", Type::Str),
    query("actor", Type::Int),
    query("from", Type::Int),
    query("to", Type::Int),
    query("q", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];
/// Analytics reads: an inclusive UTC day range, `YYYY-MM-DD`; default the last 7 days.
pub(super) const STATS_RANGE: &[Field] = &[query("from", Type::Str), query("to", Type::Str)];
pub(super) const STATS_POST: &[Field] =
    &[path("id"), query("from", Type::Str), query("to", Type::Str)];
/// A setting's value, and the proof that turning anonymity mode on asks for (the token routes').
pub(super) const VALUE: &[Field] =
    &with_reauth::<2, 9>([path_name("key"), req("value", Type::Json)]);
pub(super) const USERS: Access = Access::Require(Permission::ManageUsers);
/// Re-authentication, exactly as adding a passkey asks it (`crates/worker/src/api/passkey.rs`
/// `REAUTH_FIELDS`, a test pins the two): the stretched current password, or an assertion by one
/// of the owner's passkeys, and a Turnstile token after too many wrong proofs.
pub(super) const REAUTH: [Field; 7] = [
    opt("current_password", Type::Str),
    opt("reauth_credential_id", Type::Str),
    opt("reauth_client_data_json", Type::Str),
    opt("reauth_authenticator_data", Type::Str),
    opt("reauth_signature", Type::Str),
    opt("reauth_user_handle", Type::Str),
    opt("turnstile_token", Type::Str),
];
/// `own`, then [`REAUTH`]: `N` is `own`'s length plus seven (checked when compiled).
pub(super) const fn with_reauth<const O: usize, const N: usize>(own: [Field; O]) -> [Field; N] {
    assert!(N == O + REAUTH.len());
    let mut all = [REAUTH[0]; N];
    let mut i = 0;
    while i < N {
        all[i] = if i < O { own[i] } else { REAUTH[i - O] };
        i += 1;
    }
    all
}
/// Every write that changes who has an account, or what it may do, asks for proof (decision
/// 2026-12-31-account-changes-ask); without it `auth.reauth_required`.
pub(super) const USER_ROLE: &[Field] = &with_reauth::<2, 9>([path("id"), req("role", Type::Str)]);
pub(super) const USER_DISABLED: &[Field] =
    &with_reauth::<2, 9>([path("id"), req("disabled", Type::Bool)]);
pub(super) const USER_DELETE: &[Field] = &with_reauth::<1, 8>([path("id")]);
/// `expires_at`: UTC ms; absent = [`INVITE_TTL_MS`] from now, at most [`INVITE_MAX_TTL_MS`].
pub(super) const INVITE_CREATE: &[Field] =
    &with_reauth::<2, 9>([req("role", Type::Str), opt("expires_at", Type::Int)]);

/// A user-admin route: owner only and session only.
pub(super) const fn user_admin(
    id: RouteId,
    method: Method,
    path: &'static str,
    fields: &'static [Field],
    status: u16,
    response: &'static str,
) -> Route {
    Route {
        session_only: true,
        ..route(id, method, path, USERS, fields, status, response)
    }
}
pub(super) const OWNER: &[Field] = &[path_name("name")];
/// `lang`: the language of descriptions (`vi`, `vi-VN`); English when absent or unknown.
pub(super) const LIST_LANG: &[Field] = &[query("lang", Type::Str)];
/// `GET /api/v1/timezones?resolve=<name>`: also answer the canonical name of one zone or alias.
pub(super) const TZ_RESOLVE: &[Field] = &[query("resolve", Type::Str)];
/// `lang`: the language of labels and help (`vi`, `vi-VN`); English when absent or unknown.
pub(super) const DECLARATIONS: &[Field] = &[path_name("name"), query("lang", Type::Str)];
pub(super) const OWNER_VALUE: &[Field] = &[
    path_name("name"),
    path_name("key"),
    req("value", Type::Json),
];

pub(super) const fn route(
    id: RouteId,
    method: Method,
    path: &'static str,
    access: Access,
    fields: &'static [Field],
    status: u16,
    response: &'static str,
) -> Route {
    Route {
        id,
        method,
        path,
        access,
        also: &[],
        session_only_keys: &[],
        session_only: false,
        fields,
        max_body: MAX_BODY,
        body: Body::Json,
        variants: None,
        dedupe: None,
        status,
        note: "",
        response,
    }
}
