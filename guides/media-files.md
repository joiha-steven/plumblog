# Media files

Upload a PDF, Office file, archive, video, design file or text to the media library, and link it from a post.

`POST /api/v1/media?name=guide.pdf&mime=application/pdf&sha256=...&alt=...` with the file as the raw body, like
a picture but with no `width` or `height`. Always send `sha256` (see `blog guide write`, Media).

```sh
blog guide media-files
blog media clean
```

| Type | `mime` | Limit |
|---|---|---|
| PDF | `application/pdf` | 20 MiB |
| Word, Excel, PowerPoint | `application/vnd.openxmlformats-officedocument.{wordprocessingml.document,spreadsheetml.sheet,presentationml.presentation}` | 20 MiB |
| ZIP, 7z, RAR | `application/zip`, `application/x-7z-compressed`, `application/vnd.rar` | 20 MiB |
| MP4, WebM | `video/mp4`, `video/webm` | 20 MiB |
| Photoshop, SVG | `image/vnd.adobe.photoshop`, `image/svg+xml` | 20 MiB |
| Text, CSV | `text/plain`, `text/csv` | 5 MiB |

- The server reads the bytes, not the name: `mime` must match what the file is, else 415
  `media.type_refused` and nothing is stored. HTML, scripts and programs are never stored.
- Longer video is refused (413): host it on a video service and link it.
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
