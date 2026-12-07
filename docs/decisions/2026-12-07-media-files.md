# Media library accepts files beyond pictures (issue #286)

Status: accepted 2026-12-07 (PM). Built so far: types, upload, serving, anonymity refusal (PR 1); admin (PR 2); posts: links, `<video>` and the editor picker (PR 3); backup/restore round trip with a PDF and an mp4, and the `blog media clean` skip (`files_kept`, 415 on `stage`/`commit`) with their tests (PR 4). `width`/`height` are optional query fields (pictures only; the handler requires them for a picture). The `kind` column is written from the mime (`media_types::kind_of`), so the struct carries no second copy of it.

## Decision

The media library stores **files** as well as pictures. A file is never shown or run inside the
site origin: it is always a download (or, for mp4/webm, a `<video>` element whose source is still
served by the media route).

### Allowed types (sniffed by content; the declared `mime` must match what the bytes say)

| Class | Types | Sniff | Cap |
|---|---|---|---|
| Pictures (today) | AVIF, WebP, JPEG, PNG, GIF | existing | 20 MiB |
| Documents | PDF | `%PDF-` in the first 1 KiB | 20 MiB |
| Office | DOCX, XLSX, PPTX | ZIP + `[Content_Types].xml` names the format | 20 MiB |
| Archives | ZIP, 7z, RAR | `PK\3\4`, `7z\xBC\xAF`, `Rar!` | 20 MiB |
| Video | MP4, WebM | `ftyp` box / EBML `webm` doctype | 20 MiB (same body cap; see below) |
| Design | PSD, and SVG/AI/Figma export as *download only* | `8BPS`; SVG = XML with `<svg` root; AI = PDF-based | 20 MiB |
| Text | TXT, CSV | no NUL, valid UTF-8 | 5 MiB |

Everything else is refused: 415 `media.type_refused` with a plain message naming the detected
type ("This looks like an HTML file. Web pages cannot be stored in the library."). Always refused,
whatever the extension or declared mime: HTML, JS, executables (PE, ELF, Mach-O, scripts with a
shebang), `.svg` with `<script>`/event handlers is **not** sanitised: SVG is stored but only ever
served as an attachment, so no sanitising is promised. The extension is never trusted; the stored
`mime` is the sniffed one.

### Size caps and the free plan

- One cap, `media_body_max` (20 MiB, both plans, unchanged): the Worker takes the body once into
  the 128 MB isolate and Cloudflare's request limit is 100 MB. We keep 20 MiB for **every** type so
  no new memory profile appears; per-type caps only go *down* from it (text 5 MiB).
- **Video larger than 20 MiB is refused**, with a message that says to host it elsewhere
  (YouTube, Vimeo, Cloudflare Stream) and paste the link. Multipart or direct-to-R2 upload would
  need R2 S3 credentials or presigned URLs in the browser: a new secret and a new attack
  surface, out of scope for core. It can be a later plugin.
- The existing daily upload cap (`upload_usage`, default 2 GiB) and R2's 10 GB free storage apply
  unchanged, to files too. No per-type quota.
- Free plan CPU (10 ms): sniffing reads only the first 64 KiB, except Office, which reads the ZIP
  central directory (end of file, at most 64 KiB) to find `[Content_Types].xml`. No hashing of the
  body by the Worker (the client's `sha256` goes to R2, as for pictures). No decompression.

### Serving

`/media/<id>/<name>` for a file answers with `Content-Disposition: attachment; filename="<name>"` (the stored name is folded to a-z0-9._-, so no encoding is needed),
`X-Content-Type-Options: nosniff`, `Content-Security-Policy: sandbox`, and a `Content-Type` taken
from a fixed table keyed by the sniffed type (never from the client). Exception: mp4/webm are
served `inline` with their video type so `<video>` can play and range-seek (the existing `Range`
support applies); a video opened directly is still sandboxed and nosniff. PDF is **attachment
only**: a PDF viewer on our origin is an active-content surface. SVG is attachment only and is not
accepted as a picture. The admin's own download uses the same route with the session. Anonymous
access rules are unchanged: only media a published post uses.

### Library (admin)

- A tile for a file: type icon (drawn by class: document, sheet, slide, archive, video, design,
  text), file name, size, type label. Videos show no poster (no encoder in the Worker; none in
  the browser for v1).
- Filter `?show=` gains `pictures` and `files` next to all / no description / unused. "No
  description" applies to pictures and video only.
- Details pane: icon, name, size, type, date, used-in links, a "Description" field (used as
  link title / video `aria-label`), Download button, delete. No size-making (variants) for files.
- Upload: the picker, drop and paste accept the allowed types. The client pre-checks type and
  size and refuses with the same messages, sending nothing. Offline: the existing tray state
  ("waiting for connection") applies; nothing is stored until the request completes.

### In a post

- The editor's "Insert from library" inserts, by kind: picture, `![alt](/media/id/name)` (as
  today); file, `[Name (PDF, 2.1 MB)](/media/id/name)` as a normal Markdown link; video, image
  syntax `![description](/media/id/name.mp4)`, which `plumblog_render` turns into
  `<video controls preload="none" src=...>` when `post_media` says the item's `kind` is video
  (no new Markdown syntax). A plain link to a video stays a plain link.
  A link to any other file is an ordinary link; it counts in `post_media`, so the file is
  "in use" and public (answers anonymous GET) while the post is published, and cannot be deleted.
- Reader performance: a file link adds no request; a video has `preload="none"`, so a page that
  links files or videos loads exactly as a page with a link. Lighthouse stays 100.
- Strings (the type label, "Download") come from locale keys, en and vi.

### Anonymity mode

Pictures are scrubbed today. For files we **cannot scrub** metadata in general (Office core
properties and author, PDF `/Info` and XMP, MP4 GPS `udta`, PSD EXIF, and ZIP/7z/RAR, which can
hold photos with GPS or ODT/EPUB author fields). Rule: while anonymity is on, **only pictures
(scrubbed) and TXT/CSV are accepted**. Everything else is refused with 409 `media.anonymity_files`
("Anonymity mode is on: this file type can carry your name or location and cannot be cleaned.
Turn the mode off to upload it."). A file is never marked `stripped` (nothing scrubbed it); a
text file uploaded in the mode gets a random name. Files uploaded while the mode was off stay.
`blog media clean` never touches them: `stage` and `commit` refuse a non-picture (415), and the
status counts only pictures in `left` and reports `files_kept`. Honest, not silent. Scrubbing
Office/PDF/MP4 is a possible later decision; not promised.

### File names

A file's stored name keeps the client's stem but always takes the sniffed type's canonical
extension (`invoice.hta` with a text body is `invoice.txt`), so no runnable extension reaches
`Content-Disposition`. A picture keeps its name (it is served inline as an image).

### Backup, restore, clean

- `blog backup` already copies every R2 media object by row; files follow with no change except
  `MAX_OBJECT` (it uses `MAX_MEDIA_BODY`, same cap). Restore puts them back the same way.
  Test: a backup/restore round trip containing a PDF and an mp4.
- `blog media clean` / the five clean routes skip rows whose `kind` is not picture
  (`stripped` stays 0, they are counted separately) so the estimate and the run still reach 0.

### Data model

Migration (0031): `media.kind TEXT NOT NULL DEFAULT 'picture'` (`picture|file|video`; `kind` is the one name in SQL, Rust and TypeScript; "class" only means the icon grouping); `width`/`height`
hold the 1 x 1 sentinel for files and videos (see below), not NULL. `MEDIA_MIMES` becomes a
table in `crates/model/src/media_types.rs` (sniffer, canonical mime, extension, kind, icon class, cap,
scrubbable flag) used by the Worker, the CLI and the admin (a JSON generated from it, like
`sizes-cases.json`, so the TypeScript copy cannot drift).

#### The 1 x 1 sentinel (PM, 2026-12-07)

A file or video row keeps width = height = 1 (the table is not rebuilt). Condition: every reader checks
`kind` first. Done: the API and MCP answer null and `missing_sizes` false (`media_json`, `lacks_sizes`),
the sizes route refuses non-pictures, the reader and the preview never size or wrap a non-picture in
`<picture>` (`post_images`), a cover must be a picture (save and preview: 400 `cover_media_id`), and
backup, restore and export read no pixel size. Still to do with its PR: the admin (PR 2: types and
tiles read `kind`), video rendering (PR 3), `blog media clean` (PR 4, done). The pin test is
`tools/worker-test/media-files.test.mjs` ("a file never reaches a reader as 1x1").

## Out of scope

Direct-to-R2 / multipart upload and files over 20 MiB; video transcoding and posters; a PDF
viewer; HTML/JS/executables (never); Figma/AI *native* files (only their exports); virus
scanning (the files are never executed on the site; the download is the visitor's choice).

Size caps live only in `budgets/` files (new file per increase, base number never edited).

## PR plan

1. `media_types` sniffer + caps + refusals, upload route, serving as attachment, migration, tests
   (refused types, oversized, writer vs owner, nosniff/attachment, anonymity refusal).
2. Admin: file tiles, filters, upload checks, details, locales en/vi, offline test, UI shots.
3. Posts: link/`<video>` rendering, `post_media` use, guides (`guides/media.md`), MCP tool text.
4. Backup/restore round trip and `blog media clean` skip, docs.

No backfill of `post_media` for links: files could not be uploaded before #431, so no existing post links one, and a picture that was only linked stays private until its post is saved again, as before. Do not add a migration for it. A link to an item that no longer exists stays in the body and is simply not recorded (an embedded image to a missing item still fails the save).
