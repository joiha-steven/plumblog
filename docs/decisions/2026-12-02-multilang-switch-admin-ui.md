# 2026-12-02 multilang switch: admin UI

Settings > General > Language (`web/admin/src/settings.ts`), in the same Save as the other fields.

- Fields: Main language (`site_lang`), Multiple languages (`multilang`, a switch row like Comments),
  Other languages (`site_languages`, one checkbox row per language, shown only while on, never the
  main language). Offered: the admin's languages plus stored ones; a stored set stays as stored
  until a box is changed (the main language kept in it stays, hidden).
- Write order: `site_lang`, `site_languages`, then `multilang`, so turning on rebuilds once, from the
  final language set.
- Turning off asks first (the admin's confirm popover); Cancel writes nothing. No count line: the
  settings screen has no post counts per language, and a read for one is not worth it.
- 409 `settings.multilang_slug_clash`: each pair of post ids is shown as two links to the edit pages
  (ids only: titles would cost a read per post). Also raised on a main-language change while off.
- Editor: a new post's language is `site_lang`, read by one `GET /api/v1/settings` beside `me`
  (the frame waits for it with the font, at most 1.5 s; else the admin's language). The admin has
  no per-post language or translation UI, so there is nothing to hide while off. A 409
  `store.conflict` at `slug` links to the post that has the address (`post_id`), in the publish panel,
  its toast and an autosave's toast.
- Publish panel: while off the address shown (slug prefix, publish confirmation, View post) is
  `/<slug>`, the URL the reader serves; by_lang keeps `/<lang>/<slug>`. It comes from the one
  settings read the editor already makes (`{lang, multilang}`), so no extra request.
