# 2026-12-05 admin: a post's language and its translations

Owner decisions (2026-12-05): a new post starts in the blog language; a writer can change a post's
language and add a translation; all of it works with `multilang` on or off. "Blog language" is the
wording everywhere (never "site"/"page" language in the admin text).

## Posts list

- One row per translation group. Title, status and date are the shown version's: the blog
  language's version among those the filter matches, else the first that matches. Search and the
  status filters still work per version; a group a filter matches only through a translation shows
  that translation, and its chip is the highlighted one.
- Language chips sit over the row's last column (`VI EN FR`, a status dot each, named for screen
  readers), each a link to that version's editor, so they cannot live inside the row's link. The
  API's order is kept (stable across filters); four chips, then `+N` opening the rest as a list
  (two chips and `+N` under 600 px). The shown version is never behind `+N`.
- Trash is not grouped: each trashed version is its own row (with its own Restore) and shows its plain
  language label. Counts: the status tabs (draft, scheduled, published) count rows as shown, that is
  groups with a version in that status; the trash tab counts versions. These two rules are part of the
  API contract for the list (`counts` of the first page) and the mock answers them.

## Post settings

- Language: a select (blog language first, then stored and admin languages, "Add another
  language..." with a code field, `^[a-z]{2,3}(-[a-z0-9]{2,8})*$`). A post not yet created keeps the
  choice and sends `lang` with its first save; if the Worker refuses it (409), sync shows "Not saved" and
  the reason once and keeps the draft on the device (no retry loop). Changing the language of a saved post
  is an update like a publish step: sync sends what waits, the change goes on the version it holds, and
  the next autosave on the version the change answered with, so no "edited elsewhere" choice and no lost
  typing. The editor follows the new language (chip, text `lang`, preview, addresses).
- Translations: one row per version (code chip, language name, title, status; the current post
  first, marked "This post"). Adding is one button per blog language with no version yet
  (`+ English`), then "Another language..." revealing a validated code field. It creates a draft copy
  (title, text, tags, cover, series, written excerpt, taken from the editor as it is now, typed and unsaved text included; the slug from the title, numbered on a clash)
  linked by `translation_of`, and opens it with a note linking back to the original.
- No unlink: the API does not let `translation_group` change.

## API the admin reads (mock-first; session multilang adds them)

- `GET /api/v1/posts/{id}`: `translations: [{id, lang, title, status, slug}]`, the group's other
  non-trashed versions.
- Each `GET /api/v1/posts` row: `langs: [{id, lang, status}]`, the group's live versions; the list
  answers one row per group.
- `lang` accepted on create and update with `multilang` off; 409 `store.conflict` on `lang`
  carries `post_id`.
- Until the model carries them, `tools/admin-test/shapes.test.mjs` lets the mock answer `langs` and
  `translations`; delete its `PROPOSED` line when `crates/model` has them.

The editor boot read is unchanged (`site`: the blog language and whether multilang is on); the panel reads
`site_languages` once, when it first opens, in its own lazy chunk.
