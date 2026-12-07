# Import

Move posts, tags and images from WordPress, Ghost, Hugo, Jekyll or Zola into plumblog.

You read the old blog's export on this machine and write through the API. Token and request
conventions, Markdown rules and media upload are in `blog guide write`; use a `writer` token
(`owner` if you also add redirects).

```sh
blog guide write
blog guide api
```

## Read the source

| From | Read | Body |
|---|---|---|
| WordPress | Tools > Export WXR file (`<item>` with `wp:post_type` post or page) | HTML: convert to Markdown |
| Ghost | Settings > Export JSON (`db[0].data.posts`, `tags`, `posts_tags`) | `lexical` or `mobiledoc`; prefer `html`, convert |
| Hugo, Jekyll, Zola | `content/`, `_posts/` Markdown with YAML or TOML front matter | Markdown: strip shortcodes and Liquid tags |

Images: from the export's uploads folder, or download the URLs the posts use.

## Steps

1. Dry run first: parse everything, list counts (posts, pages, drafts, tags, images) and every
   problem (missing image, slug clash, unsupported block), and show the owner before writing.
2. Tags and series: create each once (`POST /api/v1/tags` with `slug`, `name`), keep a map
   from the old name to the new id.
3. Images: upload each file (`POST /api/v1/media`) with `sha256`, the lowercase hex SHA-256
   of its bytes, and keep a map from every old URL (full size and resized variants) to the
   answer's `src`. Then make each image's sizes and add them (`blog guide write`, "Sizes"):
   the Worker does not resize, so imported images are served at full weight until you do. Over 20 MiB: sent in parts, kept as a download (`blog guide media-files`); tell the owner.
4. Posts: convert the body to Markdown, rewrite image and internal links with the maps, then
   `POST /api/v1/posts` with the old `slug` (decoded from `%XX`; Latin folded to `a-z0-9-`, other scripts kept lowercase), `lang`, `title`,
   `excerpt` (only one the old site's author wrote; left out, it is cut from the body), `tags`,
   `kind`, and status: published posts as `published` with the original
   `published_at` (UTC ms), drafts as `draft`. Keep a log: old id, new id, outcome.
5. Old URLs: for each post whose old path differs from `/<slug>`, an owner token adds
   `PUT /api/v1/redirects` `{"from": "/2019/05/old-slug/", "to": "/old-slug"}`. A whole old folder takes one rule (at most 50; it answers only where no page or exact row does): `{"from": "/category/*", "to": "/tag/*"}` keeps the rest (`/category/news` -> `/tag/news`), `"to": "/"` sends the folder to one page. Old image URLs need one exact row each, old URL -> the upload's `src`: media paths carry ids, so no folder rule fits them.
6. Check: counts match the dry run, `GET /api/v1/media?missing_alt=true` is empty or reported,
   `GET /api/v1/media?missing_sizes=true` is empty (follow `next_cursor` to the end; else tell
   the owner to press "Make sizes" in the admin's media library), a `media.missing_sizes` notice
   on a post is a to-do, and every failure in the log is explained to the owner.

Pace: a post save is ~40 of `write_daily_rows` (25 000 a day per user, all its tokens together; Free takes
100 000 a site), so a big import spans days: on `api.daily_write_limit` stop, tell the owner, resume after `resets_at`.

## Converting

- Raw HTML is dropped by the renderer, so convert it all: `<figure>` to an image with a
  caption title, `<iframe>` YouTube or Vimeo to the bare URL on its own line, tables to GFM.
- WordPress blocks (`<!-- wp:... -->`) and shortcodes (`[caption]`, `[gallery]`): keep their
  content, drop the markers. Hugo `{{< figure >}}`, Jekyll `{% include %}`: same.
- The title is the post's top heading: shift body headings so they start at `##`.
- Comments, authors and users are not imported (no API route); say so in the report.

Re-running is safe only if you skip posts whose `(lang, slug)` already exists (409 on `slug`).
Media is safe to re-send with `sha256` (same bytes, same user: the first item, 200; without it, a
second copy). Parts carry no `sha256`: log the upload `id` and resume it rather than resend.
