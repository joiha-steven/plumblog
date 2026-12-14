# Translate

Translate a post into another language and link the two, so readers can switch between them.

You do the translating; plumblog stores one post per language, linked by a translation group.
Token and request conventions are in `blog guide write`. Translations need `multilang` on.

```sh
blog guide write
```

## Steps

1. `GET /api/v1/posts/{id}` for the source post (`markdown`, `title`, `excerpt`, `excerpt_auto`, `lang`).
2. Translate the title, the excerpt and the body. Keep the Markdown structure exactly:
   headings, lists, footnote labels, link and image targets, code blocks, math and
   `> [!NOTE]` markers stay as they are; translate only the text, including figure captions
   (the image title), image `alt` and link text.
3. Pick a slug in the target language's words: Latin scripts as `a-z`, `0-9`, `-` (drop marks),
   other scripts in their own lowercase letters (`привет-мир`, `日本語`).
4. `POST /api/v1/posts` with the target `lang` (a tag like `vi`, `pt-br`), the new `slug`,
   `title`, `markdown`, the same `tags`, `series_id` and `cover_media_id` (not `kind`: it follows the source), and
   `translation_of` = the source post's id (any post of the group works), plus the
   translated `excerpt` only when the source's `excerpt_auto` is false (written by hand); an
   automatic one is cut from the translated body by itself.
5. Status: save as `draft` and let the owner publish, unless they asked you to publish.

Errors: `translation_of` "no such post" means a wrong id; a 409 on `lang` means the group
already has that language: `PATCH` that post instead of creating another.

Any `lang` is accepted while `multilang` is `"off"` too, but then a slug is one address for the
whole site: going live with a slug another group's live post or page has, in any language, is
409 `store.conflict` at `slug` with that post's `post_id`: pick another. A slug the site uses
itself (`tag`, `series`, `archive`...) is 400 at `slug`. A 409 at `lang` also carries `post_id`.

## Updating a translation

When the source changes, list the group's posts (`GET /api/v1/posts?lang=<target>` and match
the translation group), diff the source against what was translated, and `PATCH` only what
changed, with `expected_version`.

## Style

Write as a native speaker would, not word for word. Keep names, product names, code and
numbers unchanged. Vietnamese: keep every tone mark; never strip diacritics from body text.

## What readers see

A translation is public at `/<lang>/<slug>` (the default language at `/<slug>`, see
`blog guide site`). With two or more site languages every page has a language switcher in the
header; it links to the translation when there is one. Both versions link each other for search
engines (hreflang). If a post has no translation yet, the switcher opens `/<lang>/<slug>` with
the original and a "not translated yet" notice (not indexed), so there is nothing to fill in.

## Listings and untranslated posts

A language's listings (home, tag, series, author, search) show each translation group once: the
version in that language if it exists, else the group's original, in its own language, linking
to its own page with a small language badge (`EN`). Feeds list only that language's posts.
Translate a post to give its group a native entry in that language.
