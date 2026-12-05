# 2026-12-05 Translations in the posts API while multilang is off

The admin's language UI (one row per post with its languages) needs three things from the API,
and one rule of 2026-12-01-multilang-switch changes.

- **Any `lang` is allowed while `multilang` is off.** Off no longer refuses a create, a
  translation or a language move with 409 `post.multilang_off` (the code stays in the table,
  unused, so clients that list it keep working). While off a slug is one address for the whole
  site: a live save (published or scheduled; new, or a live post's slug, language or kind
  moving) is checked by `post_slug_clash` against every live post or page of another group
  with that slug, in any language and whichever was saved first: 409 `store.conflict` at
  `slug`, `post_id` of the other. Translations count even though a translation is not served
  at `/<slug>` (once #354 lands it is at `/<lang>/<slug>`): trashing or unpublishing its
  group's main makes it the group's post at `/<slug>`, nothing checks at that moment, and a
  post would be unreachable with no error. Checking every live post is order-independent and
  needs no holder rule, so the query is also cheaper. The switch to off uses the same rule
  (`SLUG_CLASHES`: every live post once, any two of different groups with one slug), not the
  group-representative rule it had: a version takes its group's place when the others are taken
  down, and nothing checks then. Restoring from the trash to a live status is checked like a
  save. The cost: the same slug in two groups'
  languages is refused while off (by_lang allows it). The same group's versions never clash.
  A new post going live at a router-owned slug (`tag`, `series`, ...) is 400 on `slug`
  whatever its language, as an update already was. Turning `multilang` off (or changing
  `site_lang` while off) is refused, 409 `settings.multilang_slug_clash` with the `post_id`,
  while a live post or page, in any language (the main language may have changed unchecked
  while by_lang), has such a slug: by_lang allows it at `/<lang>/tag`, off would serve it where
  the router answers first.
- **A 409 names the post in the way.** `store.conflict` at `slug` (another post has that
  `/<lang>/<slug>`) and at `lang` (the group already has a version in that language) both carry
  `post_id`.
- **`GET /api/v1/posts/{id}`** adds `translations: [{id, lang, title, status, slug}]`: every
  version of the group, itself included, any status, by language (1 query by
  `posts_group_lang`; shape `post_read`).
- **`GET /api/v1/posts`**, outside the trash, is one row per translation group: its version with
  the smallest id among those that pass the filters (status, kind, language, author, tag,
  series, pinned, `q`) and are not in the trash. The trash lists one row per version, each
  restorable on its own. Every row has `langs: [{id, lang, status}]`, every version of its group
  (one query for the page, by `posts_group_lang`). `counts` of the live statuses count rows as
  shown (a group once per status); `trashed` counts versions. `PostQuery::groups`,
  `PostStore::list_group_langs` and `count_posts_by_status(.., groups)`; the reader's listings do
  not use them.

## Cost (no migration, no write path touched)

Measured natively in SQLite VM steps, which follow D1's rows read:

- Counts: `post_counts` with `groups` reads the same capped ranges of `posts_listing` plus
  one sibling probe per entry counted: 32,081 steps become 83,089 at the cap, equal on a site
  of 4,000 or 40,000 posts (bounded, like before).
- A list page: the sibling probe per row the query reads. 6,000 posts, 21 rows, kind filter
  only (which reads and sorts every post of the kind today): 270,473 steps become 285,474
  (+5.5%); a page after a cursor is cheaper. With a status filter the scan is the status's own
  range, as before.
- `langs` is one more query per page, `translations` one more per read: a few index entries.
- The plan tests pin that the probe goes through `posts_group_lang (translation_group=?)` and
  that grouping adds no sort or scan.

## Not done here

The reader still serves each group only at `/<slug>` while off (a translation 301s there): the
`/<lang>/<slug>` pages, the language labels and the concurrency of #304 are the next change.
