# Editor: a word goal per post, stored with the post

Date: 2026-12-02. Section: docs/ARCHITECTURE.md, Admin and editor.

**Decision.** A post can have a word goal: `posts.word_goal` (migration 0023), a whole number
from 1 to 1,000,000, or null for none. The word count in the editor's header (on phones, under
the text) is a key that opens a small popover: "Word goal for this post", a numeric field,
Clear and Set goal. With a goal the count reads "433 / 1,000 words" over a thin bar; at the
goal "Goal reached" and a green bar; past it "+133 over".

- The goal is a post field like tags or the excerpt (`meta.ts`): kept in the local draft,
  sent by autosave for a draft and with Update for a live post, so a dropped connection loses
  nothing and a live page never changes without Update.
- The API takes it on create and PATCH with the post's own permissions (`post.write`, and
  `post.edit_any` for another author's post); anything but 1 to 1,000,000 or null is a 400
  `input.invalid` naming `word_goal`. Only the full post returns it (GET, the save's answer,
  MCP); list rows do not.
- A save that changes only the goal is one `UPDATE ... WHERE id = ? AND version = ?`: the
  version moves (so other editors see the change), `updated_at` stays (readers see no edit), and
  no trigger, listing row, search row or media row is written.

**Why.**
- The owner chose the goal stored on the server over a goal kept in one browser: it follows the
  writer to any device.
- It is the writer's aim, not content: it must never bump "updated", a feed or a cache.

**Not chosen.**
- Kept in localStorage only: lost on another device or a cleared browser.
- A full save for a goal change: it rewrites the search index and the listing rows, and moves
  `updated_at`, for a number no reader sees.

**Known.** Everyone who can edit the post (owner and writers) and API or MCP clients with read
access to it see the goal.
