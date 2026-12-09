# Threads in the admin queue and the owner's reply (issue #621, phase C4a)

Context: the moderation queue was one flat list, so a reply was read without its parent, and the
owner could answer only from the reader page.

- **Threads are a view, not a new route.** `GET /api/v1/comments/queue?view=threads` shares the route,
  the status filter and the item shape (new keys `parent_id`, `reply_to_id`, `author`, `edited`,
  `hidden`, `thread_more`); the flat view is unchanged and stays the default.
- **A thread is never split across pages.** A thread is listed once, on the page of its first comment
  that has the asked status; the cursor is that comment's `(created_at, id)`. All of the thread's
  comments come with it, of any status, as context. A reply is "first" when its root does not hold
  the status and no older sibling does (a primary-key seek and a forced `comments_parent` seek; left
  alone the planner reads every older comment of the status per row).
- **Cap.** At most 100 replies per thread are returned; the root says `thread_more`. A long thread
  is rare and the page stays bounded.
- **A hidden parent is a stub.** A spam or trashed comment that is shown only as context comes back
  with `hidden` and no text, so the admin never prints text the owner already removed, and its reply
  keeps its place instead of becoming an orphan root.
- **The owner may reply anywhere.** The author reply needs `comment.moderate`, an approved target and
  an approved root on the same post. It does not look at the post's `comments_enabled` or the site
  switch: closing comments stops readers, and the owner answering a comment that is already public is
  not a new comment from a reader. No Turnstile or per-address limiter (the caller is signed in).
- **No edit window yet.** The reply has no `commenter_id`, so the reader's 15-minute edit rule never
  applies to it. There is no admin edit route today; when there is one it will follow the admin's
  own rules, not the reader window.
- **Why an `author_user_id` row, not a flag.** The reader page already shows `is-owner` for it, and a
  deleted user clears it (`ON DELETE SET NULL`), so no dangling flag.
