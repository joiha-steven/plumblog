# An editable footer menu, and Spring's one-row footer

Date: 2026-12-09. The owner's review of the footer.

Spring's footer repeated the site name, put the links on the right and "Powered by plumblog" on a
line of its own in another type. The owner wants one row (the credit at the start, the links at
the end, one type) and the footer links editable like the main menu.

Storage: one setting, `site_footer_menu`, the main menu's format and rules (the one parser in
`crates/worker/src/pages/menu.rs`, the one admin form in `web/admin/src/options/menu.ts` mounted
twice). Settings is a key/value table, so there is no migration. While it has no row the footer
lists Tags, Series, Archive and RSS, as before, so a site looks the same until the owner edits it;
`[]` is no footer menu, and the theme prints no `<nav>`.

Index items: both menus gain `{"index": "tags"|"series"|"archive"|"feed"}`, because the default
footer is made of them. The Worker labels them from the theme's locale (`browse.*`, `nav.feed`,
keys every theme's catalog includes) and leaves an index out while it has nothing to list, so a
theme prints one list of ready items and never branches on the kind (`kind` gains `index`).

Cost: tags and pages of both menus are read together, at most the same 2 queries as before;
links and index items need none, so the default footer adds nothing. A page that reads no menu
(404, search) still shows the footer's links and index items.

Theme data: `site.footer_nav`, the same items as `site.nav`. Landmarks: "Main" and "Footer".

Credit: "Published with plumblog", the project's name the link (the template splits the locale
text at "plumblog", so each language keeps its word order). The owner's own `credit_text` links
whole, as before; the `credit` switch still hides it.

Rejected: footer links as theme options (the main menu is a setting, and a theme switch would lose
them); index items for the footer only (one parser and one form for both menus is less code, and
an owner may want Archive in the header).
