# 2026-12-01 multilang: off or by_lang

Setting `multilang` (`api::MULTILANG_SETTING`), the JSON string `"off"` or `"by_lang"`; the API
refuses anything else (400 `settings.multilang_invalid`).

- **by_lang**: what sites did before: `site_lang` plus the valid items of `site_languages`, each
  language with its own home, tag, series and author lists (each translation group once).
- **off** (and no row): the whole site is in `site_lang`. Effective languages are `[site_lang]`
  (`parse_settings`, and migration 0021's `listing_langs` view, which reads `site_languages`
  only while `multilang` is `"by_lang"`). The main language's listing rows already list every
  group once, by its main-language version, else by the group's original. `site_languages`
  stays stored, so turning by_lang back on restores every language.
- Frozen, not dropped (changed the same day: dropping and rebuilding a large multilingual site
  passed the Free plan's 100,000 writes a day). by_lang -> off writes only a mark per language
  (`listing_frozen`, migration 0021); their rows stay, no trigger maintains them (the triggers
  that could are recreated to act on listed languages only) and nothing reads them: pages use
  the listed languages only, and `blog`'s heal skips frozen languages. Off -> by_lang (or a
  frozen language becoming the main one) makes each frozen language right as a diff, like
  0019's backfill: rows of groups gone are deleted, listing and tag rows upserted where they
  differ, counters recounted where they differ. A site off for a while pays for what changed.
  A language that is not in `site_languages` when by_lang comes back is dropped, as a removed
  language always was; while by_lang, removing a language still drops it. While off, editing
  `site_languages` writes no listing row and takes effect at the next flip on.
- Budget (`lang_budget.rs`): by_lang -> off is estimated at the save's own rows. Off -> by_lang
  is estimated, for now, like building each frozen language from nothing: an upper bound
  (the exact diff count is follow-up work), so a large site may be refused although its diff
  would fit.
- Defaults: migration 0021 stores `"by_lang"` for an existing site that uses more than one
  language (published posts or pages in two languages, or `site_languages` with a valid language
  besides the main one), `"off"` for any other existing site, and nothing for a new, empty
  database (no row is off). So no existing site changes what it lists.
- by_lang -> off is refused (409 `settings.multilang_slug_clash`, `clashes`: pairs of post ids,
  at most 50) while two posts listed in the main language, or such a post and a published page
  chosen by the same rule, share a slug: off serves them all at `/<slug>`, so one would be
  unreachable. One read, linear in the groups and pages.
- No third "one site, every language mixed" mode: with listings showing each group once it would
  list exactly what off lists, so it would only be a second name for off.

Not yet (later work): reader routing and redirects while off, badges, feeds and sitemap, and the
post rules (a new post's language and slug while off).
