# 2026-12-05 Translations are readable while multilang is off

Reverses one rule of 2026-12-01-multilang-switch ("Off: reader"): a translation's slug was a
404 and `/<lang>/<slug>` redirected to the group's representative. The owner's decision: the site
stays one listing with no switcher, but translations must be readable.

## Rule

- The **representative** (a group's `site_lang` version, else its original, the smallest id)
  stays at `/<slug>`; `/<lang>/<slug>` of the representative still 301s there. Nothing in the
  listings, feeds, `llms.txt`, search or archive changes: each group is still listed once.
- Any **other version** is read at `/<lang>/<slug>` (any language, listed or not):
  - canonical to itself, indexable, no notice;
  - the page chrome in the site language, the article in its own `lang`;
  - hreflang among the group's versions, itself included, the representative at its root URL,
    `x-default` for the `site_lang` version when there is one (the render crate no longer drops
    a post's hreflang when its language differs from the page's: the notice pages that needed
    it are gone);
  - previous/next and related posts are the representatives' (the URLs the site serves);
  - no comment form and no comment list: a group has one comment thread, on the
    representative's page (`/<slug>`), shared by every language. A reader of a translation sees
    no comments there and cannot post; the group's own page, linked from the hreflang and the
    labels, is where they read and write (`comment_target` refuses `/<lang>/<slug>/comments`
    while off).
- The representative's page also carries hreflang to the versions, read with one more query
  (`reader_translations`) only where the site stores more than one language
  (`site_languages`); a one-language site pays nothing.
- The sitemap lists every version (the representative at `/<slug>`, the others at
  `/<lang>/<slug>`) with the hreflang set; feeds and `llms.txt` stay per group.
- A stored redirect to `/<lang>/<slug>` that now has a page is followed as stored; one to a
  representative's prefixed form still resolves to its root URL.

## Cost

A representative's page: +1 query (the group's versions) on a multi-language site, none on a
one-language site. A translation's page: the post, its media, versions, neighbours and
related posts, as a by_lang post page. The sitemap reads the same rows as by_lang (a
`sitemap_reps` read becomes `sitemap`), plus the id column it already selected.

## Not here

Language labels on lists and the post head (both modes), and the concurrency of #304.
