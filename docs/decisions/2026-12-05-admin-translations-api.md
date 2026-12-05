# 2026-12-05 Translations in the posts API while multilang is off

The admin's language UI (one row per post with its languages) needs three things from the API,
and one rule of 2026-12-01-multilang-switch changes.

- **Any `lang` is allowed while `multilang` is off.** Off no longer refuses a create, a
  translation or a language move with 409 `post.multilang_off` (the code stays in the table,
  unused, so clients that list it keep working). The slug rule is unchanged and already
  right: a live save (published or
  scheduled, new or moved) is checked by `post_slug_clash` against the other groups' live
  holders of `/<slug>`, **translations included**: a translation lives at `/<lang>/<slug>`
  and holds nothing now, but trashing or unpublishing its group's main makes it the group's
  post at `/<slug>`, and nothing checks at that moment, so the slug is refused up front (409
  at `slug`, `post_id` of the holder). The cost: a translation cannot take a slug another
  group's main is at, even though it would be reachable. The reverse order (a new main at a
  slug a live translation of another group has, then that translation promoted) is not
  refused: it holds nothing yet, and checking it would forbid the same slug in two languages.
  A new post going live at a router-owned slug (`tag`, `series`, ...) is 400 on `slug`
  whatever its language, as an update already was. The same slug in two languages of one
  group never clashes.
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
