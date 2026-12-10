# Trust and block a browser, and Settings > Comments (issue #621, phase C4b)

Context: a commenter is a browser (decision 2026-12-09-comments-trusted-browsers). The owner could
only trust one indirectly, by approving a comment, and could not block one at all.

- **Two routes, no queue change.** `GET /api/v1/commenters/{id}` and `PUT .../status`. The queue item
  only gains `commenter_id`; the state and the waiting count are read when the Browser question
  opens, so the queue query and its plan stay as they were and the count is never stale.
- **Bulk is explicit and bounded.** A block with `bulk` sends the browser's pending comments to spam,
  a trust approves them; at most 500 per press, oldest first, and the answer says how many are still
  waiting. The tick shows the server's count (`500+` past the cap). A reset never takes `bulk`:
  nothing is "un-moved". Only that browser's PENDING rows are touched (a test seeds other browsers,
  old rows and non-pending rows).
- **One statement, by index.** `UPDATE ... WHERE id IN (SELECT id ... INDEXED BY comments_commenter ...
  LIMIT ?)`: left alone the planner walks `comments_status` (every pending comment of the site).
  `RETURNING id` counts the moved rows, because an approval also fires the content-version trigger and
  the change count would include it.
- **The version moves only when it must.** Trust with `bulk` approves rows (readers see them): the
  content version bumps. Block, reset and no-bulk change nothing a reader sees.
- **Log.** `commenter.moderated` (ids and counts only, never a key hash or name).
- **Undo.** The toast after a press has Undo for ten seconds: it sets the browser's state back
  (status only). Rows a bulk press moved are not moved back: that would be a second bulk with its own
  question. The log line carries the old state, so a mistake can be read afterwards.
- **Read-only facts come from the server.** `GET /api/v1/comments/setup` reports Turnstile's real state
  (site key, secret, site address) and the limits the Worker enforces; the page prints them with `{n}`
  placeholders, so a limit changed in code shows up on the page without a locale edit.
- **A home for the next steps.** The page ends with a "Notifications and email" block: text and a guide
  link only, no fields, until a sending domain exists (C5, C6 fill it in).
- **Settings > Comments.** The site switch moved from General: same key `site_comments`, same
  request. It saves as it is flipped (a section with one switch needs no Save bar) and goes back with
  the reason when refused. General keeps a link. The rest of the page is read-only text (a `dl`, not
  disabled fields): what the rules are today.
