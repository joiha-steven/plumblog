# Media

Upload images with alt text, make the sizes readers get, and find images that still need them.

Token and request conventions are in `blog guide write`.

```sh
blog guide write
blog guide media-files
```

## Upload

Upload the original bytes: `POST /api/v1/media?name=heron.jpg&mime=image/jpeg&width=1600&height=1067&sha256=...&alt=...`
with `curl --data-binary @heron.jpg`. `width`, `height`: the file's own (read them, never guess);
AVIF, WebP, JPEG, PNG or GIF, at most 20 MiB (other files, and anything over 20 MiB, which is sent in
parts and kept as a file: `blog guide media-files`). Use the answer's `src` in Markdown. Always send
`sha256`, the lowercase hex SHA-256 of the bytes you send: if it matches one of your items, that
item is the answer (200, unchanged, these bytes not checked); else R2 checks it (wrong: 400).
Always write `alt` (later: `PATCH /api/v1/media/{id}`). Delete own uploads only (owner: any); used: 409.
Free plan: keep each upload under 8 MB, and resize a bigger photo first (`blog guide limits`).

## Sizes

An upload stores none (the admin makes them in the browser), so readers get the original.
Make them (`avifenc`, `cwebp`, `npx sharp`) at 480, 960, 1600, 2400 up to the image's width, plus its own
width if under 480 or 10% past a step with one above; AVIF (quality ~50) and WebP (80), same aspect, raw:
`POST /api/v1/media/{id}/variants?mime=image/avif&width=960&height=640&sha256=...` (yours; owner: any).
Saves may answer `notices: [{"code":"media.missing_sizes","ids":[..]}]`; `GET /api/v1/media?missing_sizes=true` lists the rest (follow `next_cursor` to null).

## Albums

Two or more images alone in one paragraph, one per line with no blank line between, show as a
picture grid; a blank line between two images splits them. The admin writes this block when the
writer picks several pictures at once. Write each line with its own alt text:

```md
![The heron at dawn](/media/heron.jpg)
![The heron taking off](/media/heron-2.jpg)
```
