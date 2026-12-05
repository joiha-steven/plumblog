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
  asks from two characters (one only on Enter) and the API note says so. An FTS5 `prefix = '2 3'`
  index cut two letters to 27 ms in a drill but grew the index 71% (22.7 to 38.9 MB) and needs a
  migration that rebuilds the reader's index: a separate change with its own migration drill.
- Rows read, measured on the 2,000-post site of `reader_sql::plans::db()` as SQLite VM steps (which
  follow D1's rows read; test `list_search_reads_a_bounded_number_of_rows`): 1,439 for a word in 20
  posts, 98,481 for a word in all 2,000 (one page of 21), 19 for no hit. The cost follows the hits,
  about 49 steps each, not the size of the site; a word in every post is the worst case.
