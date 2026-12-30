# Write

Create, edit, publish and delete posts through the HTTP API, and how to call it.

```sh
blog guide api
```

`blog guide api` is the full route reference (fields, access, answers); this guide does not repeat it. Other guides use the conventions below.

## Token and requests

`blog token create --name agent` (site folder, Cloudflare token) prints a token once. `--scope`:
`read` (look only), `writer` (default; posts, media) or `owner` (also settings, themes, plugins), at most
the user's role; `--login <user>` with several owners; `--expires <days>` (default 90, at most 365). Keep it in an environment
variable, never in a file in git. `blog token list` shows tokens; `blog token revoke <id> --yes` ends one.

- Send `Authorization: Bearer $TOKEN` and JSON bodies (`curl --json`); integers only.
- `markdown` is at most 163,840 bytes of UTF-8 (the request 3x), else 413 `api.body_too_large`
  (`field`, `max_bytes`, `bytes`). Send raw UTF-8: `\uXXXX` escapes can push a long non-English
  post over (`json.dumps(..., ensure_ascii=False)`). Still too big: split it into a series.
- Times are UTC milliseconds. Lists: `limit` <= 100, then `cursor=<next_cursor>` until null. A 400 `input.invalid` on `cursor` means the cursor is stale (kept across an upgrade): start again without one.
- `GET /api/v1/posts` also returns `counts` (posts per status) on the first page; `null` when
  `cursor` is set. Find posts by their words with `q=plum+jam` (title and body, every status, with
  any other filter; each word must start a word of the post).
- Errors are `{"error": "<code>", "field": "<name>"}`: fix the named field, never retry blindly.

## Posts

- Create: `POST /api/v1/posts` with `slug`, `title`, `markdown` (`lang`: default and, while `multilang` is off, only the main language, see `blog guide translate`); `status` is `draft`
  (default), `scheduled` (needs a future `published_at`) or `published` (`published_at`
  defaults to now; a past time is allowed). `kind`: `post` (default) or `page`; changing it later changes every translation too. Add a new
  `client_id` (a UUID) per post to retry a create with no answer: it returns the same post.
  Never reuse a `client_id` for another post: a repeated one returns the existing post whatever the body.
- Slug: lowercase letters or digits of any script joined by single `-` (NFKC), 1-100 chars (tags, series, authors 64).
  Latin folds to `a-z0-9`; others stay (`日本語`). Send it decoded; URLs carry it %-encoded. A few words are reserved (`blog guide site`); one `(lang, slug)` per site (409 on `slug`).
- Edit: `GET /api/v1/posts/{id}` for the full post and its `version`, then
  `PATCH /api/v1/posts/{id}` with only the changed fields and `expected_version`. A 409
  `store.conflict` means someone else saved: read again, merge, never overwrite (a retried PATCH that already landed gets 200).
- Tags and series are ids: find or create them first (`/api/v1/tags`, `/api/v1/series`; lists are
  paged, follow `next_cursor`; tags by display name, series by slug; every row has `posts`, its
  published count, and `sort=posts` lists the most used first). Past the admin's first 1,000 tag suggestions, Create picks the existing tag.
- A post's `tags` keep their order: the first is its primary section. The owner flags sections (`PATCH /api/v1/tags/{id}`
  `{"section":true}`; order `PUT /api/v1/tags/sections`): one name in all languages, shown once it has a post there.
- Delete: `POST /api/v1/posts/{id}/trash` (undo with `/restore`); `DELETE` only from the trash and only when the owner asked.
- The answer may carry `warnings` (for example `markdown.math_invalid`): fix and save again.

## Markdown

CommonMark and GFM, footnotes, math (`$...$`, `$$...$$`; `300$` is a price), GitHub alerts (`> [!NOTE]`,
`TIP`, `IMPORTANT`, `WARNING`, `CAUTION`). No raw HTML: tags are dropped. The title is the only
top heading: start the body at `##`. A YouTube, Vimeo, X, Instagram, TikTok, Facebook or Spotify
URL alone on a line shows that player (Embeds plugin; else a link). Mark sparingly: `==text==` highlights (yellow; `=={green}text==`, `=={pink}text==`, `=={orange}text==`, `=={blue}text==`, any case),
`++text++` underlines, `@@text@@` circles with a pen (`@@{red}text@@` in red).

An image alone in a paragraph is a figure and its title is the caption: `![alt](/media/12/heron.jpg "A heron")`;
with text on its line it is small and inline. Two or more images on consecutive lines (no blank line)
are one grid, no captions, each opening the original: give each an alt.

Images and their sizes: `blog guide media`.
