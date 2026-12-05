# 2026-12-03 Admin post search

The posts list API takes `q`, and the admin's Posts and Pages screens search with it.

- One index: `q` reads `posts_fts`, the reader's search index, which already holds every post in every
  status (the app writes it in the same batch as the post). The listing adds
  `p.id IN (SELECT rowid FROM posts_fts WHERE posts_fts MATCH ?)` to its other filters, so status, kind,
  tag, order and keyset paging work unchanged. User text reaches `MATCH` only through `to_fts_query`
  (quoted word prefixes), as on the reader: operators and punctuation are plain words or vanish.
- Text without a letter or digit matches nothing and costs no query; `q` is 1-100 characters after
  trimming (at most eight words are used), else 400 `input.invalid` on `q`.
- `counts` ignore `q`: the pills count each status, as they ignore `tag`.
- Access is the list's own: every signed-in role and read token already lists every status.
- Admin: the field sits at the right of the header (the design rule: search always the rightmost
  control), kept in `?q=` like the system log's search. `/` focuses it: the list screens have no other
  shortcut, and the editor's table does not apply there. It ships in the shell (the list is the first
  screen), so the shell budget rose to 24 KiB (`scripts/admin-build` says the numbers). Phones show a
  search key that opens the field across the header, so the title stays readable.
- Cost of short prefixes: one or two letters start ~1,100 words on a 15k-post site (~700 ms). Typing
  asks from three characters (one or two only on Enter, which covers Vietnamese's many two-letter words) and the API note says so. An FTS5 `prefix = '2 3'`
  index cut two letters to 27 ms in a drill but grew the index 71% (22.7 to 38.9 MB) and needs a
  migration that rebuilds the reader's index: a separate change with its own migration drill.
- Rows read, measured on 15,000 posts (14,700 published, kind `post`) as SQLite VM steps, which follow
  D1's rows read (test `list_search_reads_a_bounded_number_of_rows`, SQL built by `listing_shape`): a
  word in 150 posts 7,376 (7,677 with `status=published`); a word in every post 688,836 (701,537 with
  `status`), about 46 per hit; no hit 14. The listing starts from the FTS hits (`posts_fts CROSS JOIN
  posts p`, as the reader's search does), because with a status filter and no ANALYZE statistics
  (D1 has none) SQLite walked `posts_admin` over every post of that status: 132,715 steps for the
  150-hit word. Cost follows the hits, not the posts or the filters. The plan test builds 13 queries
  (every filter, both orders, cursors) with `listing_shape` and asserts no scan of `posts`.
