# The main menu holds tags, pages and links

Date: 2026-12-07. Replaces the storage part of 2026-12-07-menu-tags.

A blog moving from WordPress has an About page and often an outside link (GitHub, a shop) in
its menu; the menu took tags only (#449).

Storage: one setting, `site_menu`, a JSON array of at most 8 distinct items in menu order:
`{"tag": id}`, `{"page": id}` or `{"label": "...", "url": "..."}`. Settings is a key/value table,
so there is no migration. `PUT` refuses anything else with 400 `input.invalid` (the one parser,
`crates/worker/src/pages/menu.rs`, also reads it); the reader logs and shows no menu on a bad
stored value, never the old tags in its place. Ids, not slugs, so a rename keeps the item.

Old sites: while `site_menu` has no row, the reader and the admin read `site_menu_tags` as tag
items; the admin's first save writes `site_menu`. `site_menu_tags` stays writable (scripts) but is
ignored once `site_menu` exists, and is marked deprecated in the guide and the changelog.

Pages: the group's published version in the page's language, else the site language's (the one
`/<slug>` serves while the site is in one language), else the first. One `reader_versions` query
on a cache miss, only when the menu has pages. Unpublished or deleted: left out and logged
(`menu.page_missing`), the page renders.

Links: `https://`, `http://` (with a host), `mailto:` (with an `@`) or a site path (`/x`, never
`//x`); no spaces, controls, quotes, `<`, `>`, backslash or backtick; at most 500 bytes; label 1-40
characters with no space at either end. `javascript:`, `data:` and every other scheme are refused.
A link to another origin than the site's gets `rel="noopener"`; the target is never changed.

Theme data: the existing `site.nav` list keeps its name (pushed themes read it) and each item
gains `kind` and `rel`, so a theme prints one list and never branches on the kind.

Rejected: a second setting for pages and links shown after the tags (an About page could never
come first); a menu table (a migration for eight items); per-language link labels (the owner's
links are few, and a label in two languages reads fine).
