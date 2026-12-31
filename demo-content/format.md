# Demo content

Seed for the public demo and for any throwaway site: a fictional two-person workshop blog
("Marrow & Quill"). Text and own-made images only, so every byte is ours to redistribute.

```sh
scripts/demo-import --dry-run                          # check the seed, no network
PLUMBLOG_TOKEN=... scripts/demo-import --site https://host   # check the site, print the plan
PLUMBLOG_TOKEN=... scripts/demo-import --site https://host --yes   # write
```

## Layout

- `site.json`: settings to apply (`site_lang`, `multilang`, `site_title`, `site_description`), and `theme_options`:
  options of the default theme (`list_layout`: `list`, `grid-large` or `grid-small`). `--no-settings` leaves both alone.
- `taxonomy.json`: tags (`slug`, `name`) and series (`slug`, `title`, `description`).
- `media.json`: one entry per image (`key`, `file`, `alt`, `width`, `height`, `credit`; `sizes_quality`
  is optional: the WebP quality of the smaller sizes the importer makes, 80 when left out).
- `media-src/`: the drawings, as SVG; `scripts/demo-media-render` turns them into `media/`.
- `posts/<group>/<lang>.md`: one file per language; files of one folder are translations of each other.
  The original is `en.md`, else the only file.

## Post file

```
---
slug: first-signature
title: Your first signature
excerpt: optional, one or two sentences (left out: cut from the body)
tags: [bookbinding, how-to]
series: paper-glue-thread
series_position: 1
status: published        # published | draft | scheduled
published_at: 2026-03-14T09:30:00Z   # scheduled posts use `scheduled_in: 30d` instead (days from import)
pinned: false
kind: post               # post | page
cover: coptic-stitch     # media key, optional
comments: true
---
Body in Markdown, starting at `##`. Images: `![alt](media:key "Caption")`.
```

Translations repeat `tags`, `series`, `status`, `published_at`, `cover` of the original unless they differ.

## The pictures of the three styles

`style-*.webp` and `three-styles.webp` (post `one-blog-three-styles`) are screenshots of this seed, not drawings.
Take them again when the look of a Spring style changes:

1. Start a local site and import this seed into it with a token of an owner account named Lando (the posts carry
   the name of the token's user).
2. `PLUMBLOG_TOKEN=... node tools/demo-style-shots.mjs http://127.0.0.1:PORT` writes all seven into `media/`. It needs
   Chrome and `cwebp`, and runs only against this computer.
3. Look at them, then import into a fresh site: a changed file is a new picture to a site that has the old one,
   and an existing post keeps the old one.

The cover is the first picture of the home page and its largest paint, so its 960 px size stays near 28 KB
(`sizes_quality`).
