# 2026-12-01 multilang: off or by_lang

Setting `multilang` (`api::MULTILANG_SETTING`), the JSON string `"off"` or `"by_lang"`; the API
refuses anything else (400 `settings.multilang_invalid`).

- **by_lang**: what sites did before: `site_lang` plus the valid items of `site_languages`, each
  language with its own home, tag, series and author lists (each translation group once).
- **off** (and no row): the whole site is in `site_lang`. Effective languages are `[site_lang]`
  (`parse_settings`, and migration 0021's `listing_langs` view, which reads `site_languages`
  only while `multilang` is `"by_lang"`). The main language's listing rows stay as they are: they
  already list every group once, by its main-language version, else by the group's original.
  `site_languages` stays stored, so turning by_lang back on rebuilds every language as before.
- Switching is a settings save: the 0019 settings triggers (recreated by 0021 to also fire on
  `multilang`) drop or build the other languages' rows in the same statement, and the language
  budget (`lang_budget.rs`) estimates a flip like dropping or adding those languages; editing
  `site_languages` while off writes no listing row.
- Defaults: migration 0021 stores `"by_lang"` for an existing site that uses more than one
  language (published posts or pages in two languages, or `site_languages` with a valid language
  besides the main one), `"off"` for any other existing site, and nothing for a new, empty
  database (no row is off). So no existing site changes what it lists.
- by_lang -> off is refused (409 `settings.multilang_slug_clash`, `clashes`: pairs of post ids,
  at most 50) while two posts listed in the main language share a slug: off serves every listed
  post at `/<slug>`, so one of them would be unreachable. One read, linear in the groups.
- No third "one site, every language mixed" mode: with listings showing each group once it would
  list exactly what off lists, so it would only be a second name for off.

Not yet (later work): reader routing and redirects while off, badges, feeds and sitemap, and the
post rules (a new post's language and slug while off).
