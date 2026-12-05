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
- Budget (`lang_budget.rs`, `d1/frozen_diff.rs`). by_lang -> off: the save (2 rows) plus one
  `listing_frozen` mark per language; reads 141 plus 15 per frozen language, whatever the
  site's size (the settings triggers' drops test the mode inside their language list, so off
  finds no language and visits no row: 2,443 -> 171 rows read at 600 posts, about 7,600 -> 186
  at 2,000).
  Off -> by_lang: per frozen language one counting read (`DIFF_SQL`, modelled on the heal's
  `read_sql`) of what its rebuild changes: listing rows new, changed (of them, changing
  nativeness), gone; tag rows new (of them native), changed (of them changing nativeness),
  gone (of them native). Writes, in D1 rows: `5.5 new + 3.4 changed + 3.7 flipped + 3.5 gone`
  per listing row, `3 new + 2 changed + 1 flipped + 2 gone + 1 per native new or gone` per tag
  row (native rows also move the partial counter indexes), rounded up, plus 1 for the mark,
  plus the save. Reads: `3 x published posts + 4.3 x (stored + resulting listing rows) + 2.9 x
  (stored + resulting tag rows) + 4 per listing row and 6 per tag row changed`: every statement
  of the rebuild reads the whole language whatever changed, so only writes shrink with the
  diff. Factors fitted on D1's `rows_written`/`rows_read` over 36 flips (600 to 2,000 posts,
  1 to 3 tags per post, each kind of edit alone): writes within 7%, reads within 3%;
  `multilang-switch.test.mjs` holds them to 10% and 15% (as `lang-budget.test.mjs`).
  The counting read costs about what the rebuild reads, so it runs only when needed: first the
  rebuild's floor (its reads with nothing changed, from the counters) must be under
  the flip's read limit (`api::MULTILANG_FLIP_MAX_READS` since 2026-12-02) (else refused before any diff read); then each frozen
  language's bound is tried (`bound_rows`: every wanted key new and every stored key gone at
  the native factors, wanted sizes from the main language; a changed row costs less than both);
  when the bound fits the day and the read limit it is reserved and settled to the real rows
  after the request, and the diff is not read. Three frozen languages at 2,000 posts: 94,608
  estimated vs 93,587 read by D1 after no edit, 100,509 vs 102,593 after 200 edits (the
  per-language post term holds). At 15,000 posts with three frozen languages (the scale
  fixture) the floor is about 1,057,000, so turning on is refused by the read cap. Changed
  2026-12-02 (`2026-12-02-multilang-dirty-set.md`): turning on rebuilds only the groups changed
  while off, and the read cap became a per-save share of the Free day.
- Defaults: migration 0021 stores `"by_lang"` for an existing site that uses more than one
  language (published posts or pages in two languages, or `site_languages` with a valid language
  besides the main one), `"off"` for any other existing site, and nothing for a new, empty
  database (no row is off). So no existing site changes what it lists.
- by_lang -> off is refused (409 `settings.multilang_slug_clash`, `clashes`: pairs of post ids,
  at most 50, and `clash_posts`: id, title, slug and lang of each post in them, one read by primary key) while two posts listed in the main language, or such a post and a published page
  chosen by the same rule, share a slug: off serves them all at `/<slug>`, so one would be
  unreachable. One read, linear in the groups and pages. Since 2026-12-02 scheduled posts and
  pages that will hold their group's slug count too ("Off: writing posts").
- 2026-12-02 A `site_lang` change while off is refused the same way, for the new main language:
  it changes which post of each group off serves (group G with en `a` and fr `x`, group H with
  only en `x`: fine in en, two posts at `/x` in fr). That language's `listing` rows are frozen
  or missing, so the pairs are chosen from `posts` by the triggers' rule (one read, about 2
  rows per published post). `tools/worker-test/multilang-main-lang.test.mjs`.
- No third "one site, every language mixed" mode: with listings showing each group once it would
  list exactly what off lists, so it would only be a second name for off.

## Off: writing posts

Added 2026-12-02 (`crates/worker/src/api/v1/posts.rs`: `LangRule`, `refuse_slug_clash`). The
same rules for the admin, API tokens and MCP (one dispatch); by_lang keeps its rules.

- `lang` is optional on create, in both modes: without it a post is in `site_lang`, decided by
  the Worker (the admin editor no longer sends its UI language).
- Off, create (a translation through `translation_of` included) in any other language: 409
  `post.multilang_off` at `lang`, nothing written. The message says where to turn it on.
- Off, update: a post keeps its stored language (absent, or the same value), so an article in
  another language stays right; moving it to `site_lang` is allowed, to any other language
  refused the same way.
- Off, a save that makes the post hold its group's `/<slug>` at a slug another group's
  holder (post or page) has: 409 `store.conflict` at `slug` with that post's `post_id` (the
  code the admin already shows as "address taken"). Holders: a published post when no
  published post of its group and kind comes first (in `site_lang`, else a smaller id), as the
  reader serves it now; a scheduled post when no published or scheduled one comes first, as
  the reader will serve it once published. Scheduled posts count so that the check when one
  is scheduled is enough: the cron's `publish_due` publishes with no check, and needs none
  (a later save at that slug, published or scheduled, is refused). Checked when the post goes
  live (published or scheduled), or a live post's slug, language or kind changes; a body edit
  or scheduled -> published reads nothing more. The same holders for the off and `site_lang`
  checks above (`SLUG_CLASHES` adds the scheduled ones to the listing rows). One read
  (`d1::lang_budget::POST_SLUG_CLASH`): `posts` has no index on slug alone, so it walks the
  site's languages on `posts_lang_slug` and seeks each at the slug (about two rows per
  language, plus a group seek per post found).
- Off, a stored post of another language going live, or a live one changing slug, language or
  kind, at a router-owned slug (`pages::routes::RESERVED`: `tag`, `series`...): 400
  `input.invalid` at `slug`, since off serves it at `/<slug>` (by_lang refuses those in the main
  language only, and a new post while off is in the main language). Any live post, not only its
  group's holder: a sibling taken down later would make it the holder.
- Restoring from the trash to a live status (published or scheduled) is a save like going live:
  the same router-owned (400) and clash (409) refusals, the post staying in the trash
  (2026-12-05-admin-translations-api).
- Not refused: unpublishing or trashing (taking content down must always work); two saves racing to the same slug
  (no index can hold a derived rule; the check reads, then the save writes, so two concurrent publishes can both pass: issue #304). Both surface as a clash when `multilang` is turned off
  again or `site_lang` changes; until then one of them is unreachable at `/<slug>`.
- `blog restore` writes D1 rows directly, not through the API: restored data is never refused.


## Off: reader

- **Representative** of a group, for the main language: its published row of that kind in the main
  language, else the published row with the smallest id (original), whatever its language. Posts
  and pages each follow it among their own kind (the rule of the slug-clash check). A group is
  listed, linked and served by it only.
- `/<slug>`: the main-language row with that slug, else a representative in another language with
  that slug; the main language wins when two groups share the slug. One statement
  (`reader_post_rep`): a `posts_lang_slug` seek per language (a loose index scan finds the
  languages, a few rows) and a `posts_group_lang` probe per candidate; no scan, no new index. Chrome
  is the main language's, the article keeps its own `lang`; no notice, `noindex`, hreflang, badge
  or switcher (`Site.mark_languages` false; by_lang sets it true, so its output is the same bytes).
  A translation's slug is a 404.
- `/<xx>/<slug>` (`xx` not the main language): 301 to `/<slug>` of the representative of that
  post's group (`reader_rep_link`, one statement), 404 when there is no such post. Every other
  `/<xx>/...` (home, `/page/N`, tag, series, author, `/tag`, `/series`, search with its query,
  feeds) is a 301 to the same path without the prefix, built from the path (`unprefixed`), never a
  `redirects` row, so nothing is written and turning by_lang back on needs no cleanup. `/abc/`
  stays the trailing-slash form of a post `abc`.
- Links: `Settings::post_url` is `/<slug>` while off, so lists, related, neighbours, feeds, sitemap,
  JSON-LD, search and the canonical agree. A representative's tag, series and author links follow
  the existing unlisted-language rule.
- Feeds, sitemap and `llms.txt` list the representatives (`ReaderFilter::Reps`, `reader_feed_reps`,
  `reader_sitemap_reps`: an ordered walk of `posts_by_date` with a group probe for rows in other
  languages), not the strict main-language rows by_lang keeps. Search was already by group.
- Frozen rows stay unread: the only listing rows read are the main language's, and the walks above
  read `posts` only.
- Archive: `/archive/<year>` lists and `/archive` counts the representatives only
  (`ReaderFilter::YearReps`, `reader_years_reps`, `reader_year_counts_reps`; `Settings::reps()`
  picks them), so a year with translations alone is not a year and every row links `/<slug>`.
  Each is one ordered range of `posts_by_date` with a `posts_group_lang` probe per row in another
  language (`represents`), no scan of `posts`; by_lang still lists every row.
- Prev/next and related posts: among the representatives whatever their language
  (`reader_neighbours_reps`, `reader_related_reps`), so an original in another language has both
  and sits between the main posts around it. Neighbours are two LIMIT 1 walks of `posts_by_date`
  that stop at the first representative; related keeps the tag-bounded candidates of by_lang and
  filters them by `represents`.
- Taxa: the tag, series and author pages exist when the main language's listing has an entry,
  whatever the entry's language (`in_lang` is not a 404 test while off), so a tag used only by an
  original written elsewhere has a page, an index entry, a count and a sitemap line
  (`reader_{tag,series,author}_pages_reps`, `reader_{tag,series}_counts_reps`: one probe of the
  listing per taxon; counts by primary key and sorted, a few rows per tag). A post page links the
  site language's taxon pages, with no per-tag lookups. The footer's Tags/Series flags count the
  same listing (one probe each).
- `/<word>/` and `/<xx>/...`: `/<word>/` is a post with a trailing slash (the main language's or a
  representative), else, for a language in the stored `site_languages`, the path without the
  prefix; any other word is a 404 (a stored redirect may answer), never a redirect home.
- Renames: a post renamed in another language left `/<lang>/<old>`; `/<old>` also looks under each
  stored language, and a target `/<lang>/<slug>` is answered as its representative's root URL, so
  the old address is one hop.
- Comments: the form posts to `/<slug>/comments` for any representative. `comment_target` finds
  the post through `reader_post_rep`; a translation and every `/<lang>/<slug>/comments` is a 404.
  Webhook and moderation links (`PostUrls::url`) keep `/<lang>/<slug>`: for a translation `/<slug>`
  would name another post, and the redirect resolves the rest.
