# Admin screens for tags, series and redirects

Date: 2026-11-30. Section: `docs/ARCHITECTURE.md`, Admin and editor (screens) and AI surface (API).

## Decision

- Tags and Series are screens of their own (`/admin/tags`, `/admin/series`), reached from the
  sidebar's tag block ("All tags", "Series") from 1100 px and from a "more" (three dots) menu beside "New post"
  below it. Not sub-items under Posts: those are post states with a dot and a count.
- Redirects are a Settings section (owner only), as the API already required `settings.manage`.
- One "more" (three dots) row menu on all three lists, on the shared list rows, so they look and behave alike.
- Rename, merge and delete. Merge is one D1 batch: links (or series membership) move to the
  target, the source is deleted, versions bump, and its address redirects to the target's.
  A tag or series address change leaves a redirect per language, like an author's (#206 rules:
  chains and loops collapsed, rename races guarded).
- Confirms name the number of posts affected from `GET .../{id}/usage`: one indexed COUNT for one
  item, counted like the sidebar (posts, not pages, not in the trash), so the two numbers agree.
- No count per list row yet: counting each row would read up to the tag's links per row per page.
  The row has an empty count cell; the per-tag counters (#207) can fill it through the list API.
- `PUT /redirects` now refuses a loop (`redirect.loop`) instead of silently deleting the other row:
  the owner must learn that their new row would send visitors in a circle.
- The redirect list pages by `from` (keyset) when asked; without `limit`/`cursor` it answers every
  row as before, for the CLI and MCP.

## Why not

- A native select for the merge target: unusable with thousands of tags. A type-to-filter picker
  reads list pages only until it has matches; it is a seam for the editor's tag combobox.
- Links at the end of the posts filter row on phones: off-screen in a horizontal scroller and
  mixed with status filters.
