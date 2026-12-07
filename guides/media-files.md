# Media files

Upload a PDF, Office file, archive, video, design file or text to the media library, and link it from a post.

`POST /api/v1/media?name=guide.pdf&mime=application/pdf&sha256=...&alt=...` with the file as the raw body, like
a picture but with no `width` or `height`. Always send `sha256` (see `blog guide write`, Media).

```sh
blog guide media-files
blog media clean
```

| Type | `mime` |
|---|---|
| PDF | `application/pdf` |
| Word, Excel, PowerPoint | `application/vnd.openxmlformats-officedocument.{wordprocessingml.document,spreadsheetml.sheet,presentationml.presentation}` |
| ZIP, 7z, RAR | `application/zip`, `application/x-7z-compressed`, `application/vnd.rar` |
| MP4, WebM | `video/mp4`, `video/webm` |
| Photoshop, SVG | `image/vnd.adobe.photoshop`, `image/svg+xml` |
| Text, CSV (at most 5 MiB) | `text/plain`, `text/csv` |

Up to 20 MiB a file goes in one request (above). Larger, up to `file_max_bytes` (`GET /api/v1/media/usage`;
500 MiB unless the owner changed the setting `media_file_max_bytes`), it goes in parts (below).

- The server reads the bytes, not the name: `mime` must match what the file is, else 415
  `media.type_refused` and nothing is stored. HTML, scripts and programs are never stored.
- Over `file_max_bytes`: 413 with `limit_bytes`. Host longer video on a video service and link it.
- The answer has `kind`: `picture`, `file` or `video`. `width` and `height` are null for a file or video.
- Files are downloads (`Content-Disposition: attachment`), never shown in the page; only video plays
  in the page. A file reaches readers only while a published post uses it.
- Anonymity mode on: only pictures (scrubbed) and text are taken (the rest 409 `media.anonymity_files`),
  because PDF, Office, video and archives carry names and places that cannot be removed. Names are random.
  `blog media clean` never touches files: it counts them as kept (`files_kept`).
- Files have no smaller sizes; the sizes route answers 415 for them.

In a post (Markdown, no new syntax; use the answer's `src`):

- A file is a link that names its type and size: `[Annual report (PDF, 2.1 MB)](/media/12/report.pdf)`.
- A video is written like a picture: `![How it works](/media/13/demo.mp4)`. The reader gets a player that
  loads nothing until played; the description is its accessible name. A plain link to a video stays a link.
- A linked file or video counts as used: public while the post is published, and not deletable.
- A file is never a cover (`cover_media_id` takes pictures only).

## Files over 20 MiB: upload in parts

Any allowed type but a picture: a picture over 20 MiB is taken only from the admin, which removes its
location first, and kept as a download (a token gets 403 `auth.forbidden`); send one under 20 MiB instead.

1. `POST /api/v1/media/uploads` JSON `{"mime", "name", "alt", "bytes"}` → 201 `{id, part_bytes, parts, done}`.
   All of `bytes` counts against today's upload cap now; 20 MiB or less is 400 (use the single upload).
2. `PUT /api/v1/media/uploads/{id}/parts/{n}` for n = 1..`parts`, raw bytes, each exactly `part_bytes`
   but the last (`dd if=F bs=$part_bytes skip=$((n-1)) count=1`); a wrong length is 400, nothing stored.
   Sending a part again replaces it.
3. `POST /api/v1/media/uploads/{id}/complete` → 201 the media item (again: 200); missing parts: 409
   with `missing` ranges `[[first, last]]`. Dropped connection: `GET /api/v1/media/uploads/{id}` lists
   `done`; send the rest. Give up: `DELETE` the upload (unsent bytes go back to the cap). Not
   completed in 24 hours: removed by the site. No `sha256` is kept, so resume rather than resend.
   Anonymity mode on: 409 `media.anonymity_files`. MCP has no upload tool.
