# Import

Move posts, tags and images from WordPress, Ghost, Hugo, Jekyll or Zola into plumblog. An owner can
import WordPress without you: Settings > Import takes the Tools > Export file (not its pictures: they stay on the old site).
Otherwise read the export here and write through the API (`blog guide write`; uploads: `blog guide media`)
with a `writer` token (`owner` to add redirects).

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
   problem (missing image, slug clash, unsupported block, body over 163,840 bytes): show the owner.
2. Tags and series: create each once (`POST /api/v1/tags`: `slug`, `name`); map old name to id.
3. Images: upload each file with `sha256` and keep a map from every old URL (resized ones too) to
   the answer's `src`. Then make and add each image's sizes: the Worker does not resize. An image over
   20 MiB is refused to a token (`blog guide media-files`): tell the owner.
4. Posts: convert the body (below), rewrite image and internal links with the maps, then
   `POST /api/v1/posts` with the old `slug` (decoded from `%XX`; Latin folded to `a-z0-9-`, other
   scripts kept lowercase), `lang`, `title`, `excerpt` (only one the old site's author wrote; left
   out, it is cut from the body), `tags`, `kind`, and status: published posts as `published` with
   the original `published_at` (UTC ms), drafts as `draft`. Keep a log: old id, new id, outcome.
5. Old URLs: add redirects with an owner token (`blog guide redirects`).
6. Check: counts match the dry run, code blocks and their languages too;
   `GET /api/v1/media?missing_alt=true` is empty or reported; `missing_sizes=true` is empty (follow
   `next_cursor`; else the owner presses "Make sizes" in the media library); explain every failure.

Pace: a post save is ~40 of `write_daily_rows` (25 000 a day per user; Free takes 100 000 a site),
so a big import spans days: on `api.daily_write_limit` stop, tell the owner, resume after `resets_at`.

## Converting

- Raw HTML is dropped by the renderer, so convert it all: `<figure>` to an image with a
  caption title, `<iframe>` YouTube or Vimeo to the bare URL on its own line, tables to GFM.
- Code blocks: make every `<pre>` or code shortcode a fenced block whose info string is the
  source's language: `wp:code`/`wp:syntaxhighlighter` "language", `[code lang=]`,
  `[sourcecode language=]`, `brush:`, `class="language-x"`/`lang-x`, Hugo/Jekyll `highlight x`.
  None named: no language; never guess.
- WordPress blocks (`<!-- wp:... -->`) and shortcodes (`[caption]`, `[gallery]`): keep their
  content, drop the markers. Hugo `{{< figure >}}`, Jekyll `{% include %}`: same.
- The title is the post's top heading: shift body headings so they start at `##`.
- Each image alone in a paragraph, blank lines around it, or it loses its caption.
- A body over 160 KiB is refused (`api.body_too_large`): send raw UTF-8 (`blog guide write`).
- Comments, authors and users are not imported (no API route); say so in the report.

Re-running: skip posts whose `(lang, slug)` exists (409 on `slug`). Media re-sent with `sha256`
returns the first item (without it, a second copy); parts carry none: log the `id` and resume.
