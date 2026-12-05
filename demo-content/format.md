# Demo content

Seed for the public demo and for any throwaway site: a fictional two-person workshop blog
("Marrow & Quill"). Text and own-made images only, so every byte is ours to redistribute.

```sh
scripts/demo-import --dry-run                          # check the seed, no network
PLUMBLOG_TOKEN=... scripts/demo-import --site https://host   # check the site, print the plan
PLUMBLOG_TOKEN=... scripts/demo-import --site https://host --yes   # write
```

## Layout

- `site.json`: settings to apply (`site_lang`, `multilang`, `site_title`, `site_description`).
- `taxonomy.json`: tags (`slug`, `name`) and series (`slug`, `title`, `description`).
- `media.json`: one entry per image (`key`, `file`, `alt`, `width`, `height`, `credit`).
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
