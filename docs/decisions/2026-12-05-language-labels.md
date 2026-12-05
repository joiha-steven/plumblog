# 2026-12-05 Language labels on posts

The owner's decision: a post written in several languages shows which, in both `multilang`
modes (off and by_lang), so a reader can open another version.

## Rule

- **Where**: list rows, grid cards and the post page of the spring theme. Core passes the data
  (`lang_labels` on each entry and on the post); the markup, order and look are the theme's
  (`entry.html` macro `lang_labels`, locale keys `lang_labels.*` and `lang_short.<code>`).
- **What**: `EN | VI | FR`, only the languages the group really has (published versions), the
  one being shown marked (`aria-current`, not a link). Each other label links that version
  with `hreflang` and `lang`, and a title with the language's own name.
- **Which URL**: by_lang links `/<lang>/<slug>`. While off, the group's own post is at
  `/<slug>` and any other version at `/<lang>/<slug>` (decision `2026-12-05-off-translations`).
  Off keeps one listing (each group once) and no switcher: the labels are the only mark.
- **A post with one language** shows nothing; a site with one stored language reads nothing
  extra.
- **Not covered**: search results carry no labels (they list hits, not groups).

## Cost

One extra read per list page, only when the site stores more than one language: the published
versions of the page's posts (`reader_versions`: each post by primary key, its group by
`posts_group_lang`), one statement for the whole page, nothing written. Pages with one stored
language run the same queries as before.
