# Comments are one module, split before they grow (issue #621, phase C1)

Context: the owner decided on 2026-12-09 that comments are essential, so we keep our own system
(trusted browsers, one-level replies, notifications, email). Comment code sat in nine places
(markdown, store, three Worker files, the post page, the admin, Spring). Five more phases would
have spread it further. C1 moves what exists into one layout with no behaviour change; the later
phases build on it.

## Module boundaries
- `crates/comments` (no I/O; depends only on `model` and `markdown`) owns the types
  (`CommentStatus`, `Comment`, `NewComment`, counts), the limits and form check (`check`), when a
  post is open, the moderation actions and who may do them, the pure parts of the gate (Turnstile
  token shape, the per-address check counter, the comment rate numbers), and the view model the
  post page hands to a theme (`view`, `Comments`, `CommentItem`). Nothing else in core knows
  these rules. Later phases add to it: the trust key (derivation and hash), the edit window,
  threading and notification events.
- `crates/store` keeps the `CommentStore` trait, `QueuedComment` (it names `PostStatus`, a store
  type), the in-memory impl, and the thin async helpers that glue a store to the rules
  (`submit`, `moderate`, `site_enabled`, `set_site_enabled`). They need `CommentStore` and
  `LogSink`, so they cannot live in a crate with no store. They only call the rules; they hold
  none. `plumblog_store::comment::*` and the type re-exports keep their old paths.
- `crates/worker/src/comments/` is the one Worker folder: the route (`mod.rs`: form, gate, 303),
  the moderation API (`api.rs`) and the D1 impl (`d1.rs`). The two files that belong to other
  module trees (`d1/`, `api/v1/`) are declared there with `#[path]`, so their private helpers
  resolve unchanged. C2 may fold them into real submodules once the helpers are shared.
- Mail (C6) is a separate core service (`crates/mail`, `crates/worker/src/mail/`). Comments never
  call it: they emit events (`comment.created`, `comment.approved`, `comment.replied`) on the
  existing system log and webhook path, and mail subscribes. Password reset and invites reuse mail
  the same way.
- A check enforces this (`scripts/check-comments-boundary`, with a self-test of planted cases, both
  in `scripts/check`): Rust outside the allowed places may not run SQL on `comments` (any case,
  any whitespace, quoted or not), use any `ErrorCode::Comment*` code, or mention
  `render_comment`. Allowed: `crates/comments/`, the store's comment files and contract suite,
  `crates/worker/src/comments/`, `crates/markdown/`. Tests are not exempt. A short named legacy
  list (the error-code table, the HTTP status map, export listing, media cleanup, deploy
  self-test, page and trigger tests, the theme-check sample, the dump test) may only shrink.
- The Worker's rate-limit calls (`rate.rs`) and the comment-target lookup (`target.rs`) moved into
  the folder too; `api/limit.rs` and `pages/` keep no comment code.

## Theme contract (C3a built; C3b is the script)
- Core passes `comments`, a view model: threads with replies, counts, form state (open or closed,
  why closed, errors), flags (trusted, can edit until...), the author badge, `lang`, and the URLs
  for submit, preview, edit and paging. Today's flat `Comments`/`CommentItem` is its first shape.
- Layout stays in theme templates. Core ships an optional default partial `core/comments.html` and
  a `comments` core sheet, both opt-in like the other core sheets. A theme includes the partial or
  ships its own `comments.html` against the same view model; `blog theme check` validates it and an
  unknown field is an error. Decided: the check runs on the theme's own partial only, since the
  core partial is covered by core tests.
- Typography: the sheet takes engine tokens only. Comment bodies use the core `text` rules in a
  named **compact** context, defined in the typography engine: one step smaller, same leading, same
  measure, so the reader and the preview match. No literal font, size or leading
  (`check-typography`). Colors come from `--c-*` and motion from the `motion` tokens.
- JS is progressive: the form works with no JS (POST, then 303). A core `comments.js`, loaded only
  when the post has comments open, adds inline reply, your own pending comment, the preview and
  edit/delete in the window. It has its own size budget and counts under the theme JS cap. The
  preview is the server's `render_comment`, never a second renderer.

## Data and policy planned for C2 (not in this change; forward-only migrations, migration-drill)
- `commenters`: id, key hash, name, status (`new`, `trusted`, `blocked`), created.
- Trust key: 32 random bytes; only their SHA-256 is stored (random input needs no salt; lookup is
  by hash). Cookie `__Host-pb_commenter`, `Secure; HttpOnly; SameSite=Lax; Path=/`, Max-Age 400
  days (the browser cap). No rotation per comment. Revoke by blocking the commenter row. A "forget
  this browser" link beside the form clears the cookie.
- Edit window: the server accepts an edit or delete only when `now - created_at <= 15 min` (never
  measured from `edited_at`) and the key hash matches the comment's `commenter_id`.
- Blocked: a blocked commenter's new comments are stored straight as `spam`, and the commenter
  sees the same "awaiting moderation" answer, so spammers are not tipped off. Clearing the cookie
  gives a new `new` commenter; accepted, since it only buys moderation again.
- `comments` gains `commenter_id`, `author_user_id` (owner or writer replies), `reply_to_id` (the
  comment answered) and `edited_at`. `parent_id` stays the thread root, so one level is a rule of
  the module (a reply to a reply stores the root as `parent_id` and the answered one as
  `reply_to_id`), not of the schema.
- `comment_subscriptions` (C6): comment or thread, email, confirm-token hash, `confirmed_at`.
  - The email is stored plain, because sending needs it. It never appears in API answers, logs,
    webhook payloads or the system log. It is in backups: it is the owner's data.
  - Unconfirmed rows are deleted after 48 hours by the daily job. On unsubscribe the row is
    deleted, so there is no `unsubscribed_at` column.
- Rows written per comment are measured against the D1 Free budget before C2 merges.

## Not changing
Behaviour, HTML, migrations and tests. Every existing test stays as it was; the six that tested
moved code moved with it.
