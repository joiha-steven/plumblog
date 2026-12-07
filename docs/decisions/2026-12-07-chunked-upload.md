# Files over 20 MiB upload in parts (multipart)

Status: accepted 2026-12-07 (owner). Corrects decision 2026-12-07-media-files, which put files
over 20 MiB out of scope on the belief that multipart upload needs R2 S3 credentials.

## Correction

Multipart upload does **not** need S3 credentials or presigned URLs. The R2 Workers binding
the site already has (`MEDIA`) offers `createMultipartUpload`, `resumeMultipartUpload`,
`uploadPart`, `complete` and `abort` with no extra secret. The browser never talks to R2: it sends
each part to the Worker, which streams it into R2.

## Decision

- **Pictures up to 20 MiB: unchanged.** One request, location scrubbed, sizes made in the browser.
- **Anything over 20 MiB of an allowed type is a file**, uploaded in parts and stored with no
  sizes. That includes a picture: a picture over 20 MiB is stored with the mime
  `application/octet-stream` (kind `file`), so every reader path that keys on the mime (tiles,
  links, serving as an attachment, no `<picture>`, no sizes) treats it as a file with no new code;
  its stored name keeps the sniffed type's extension (`painting.jpg`). The admin says so before
  the upload: it will be attached as a file, and a version under 20 MB is needed to show it in a
  post. Video over 20 MiB keeps its video type and plays in `<video>` (range requests already work).
- **Largest file**: the setting `media_file_max_bytes`, default 500 MiB on both plans (the plan
  limits table, `file_upload_max`), range 20 MiB (no file over the picture cap) to 5 GiB. Owner
  sets it in Settings > Media. The daily upload cap still bounds it.
- **Part size**: 10 MiB (`api::UPLOAD_PART_BYTES`), every part but the last exactly that (R2
  needs equal parts of at least 5 MiB). The Worker holds at most one part at a time and in fact
  holds none: the request body is handed to `uploadPart` as a stream.

## Protocol (`/api/v1/media/uploads`, permission `media.upload`, same as a single upload)

1. `POST /api/v1/media/uploads` `{mime, name, alt?, bytes}`: refuses anonymity mode on (409
   `media.anonymity_files`: nothing over 20 MiB can be scrubbed), an unknown type or one with its
   own lower cap (text), `bytes` up to 20 MiB (use the single upload), and `bytes` over the
   setting (413 with `limit_bytes`). Reserves the whole `bytes` against the daily upload cap,
   creates the R2 multipart upload and a `media_uploads` row. Answers 201 `{id, part_bytes,
   parts, done: []}`.
2. `PUT /api/v1/media/uploads/{id}/parts/{n}`: raw body, `Content-Length` must be exactly the
   part's size; a wrong size or `n` outside the upload is 400 with a plain message and a Worker
   log line, before the body is read. Streams the part to R2 and records its etag. Sending the
   same part again replaces it: harmless.
3. `GET /api/v1/media/uploads/{id}`: which parts are stored, so a client that lost its
   connection resumes from there.
4. `POST /api/v1/media/uploads/{id}/complete`: every part must be stored (409 with the missing
   numbers). Completes the object, checks its size, sniffs its first (and for ZIP-based types
   last) 64 KiB with the same sniffer as a single upload (a refused type deletes the object), then
   writes the media row. Calling it again answers the same item.
5. `DELETE /api/v1/media/uploads/{id}`: aborts the upload; the reserved bytes of parts never
   stored are given back.

Only the uploader sees or touches its upload (anyone else gets 404). No SHA-256 is stored for a
file uploaded in parts: the Worker cannot hash 500 MiB within the CPU budget and R2 does not check
a multipart object's whole hash, so a row never carries a hash its bytes were not checked against
(the single upload's rule). A retried import resumes instead of relying on the hash.

## Cleanup

An upload not completed within 24 hours is aborted by the cron (`jobs`, every 10 minutes, a
bounded number per run): the R2 parts are removed, the bytes of parts never stored are given back,
the rows deleted. R2's own default bucket rule (abort incomplete multipart uploads after 7 days)
stays as the backstop if the cron is ever off.

## MCP, backup

MCP has no upload tool (a JSON-RPC message cannot carry file bytes), so it refuses every upload,
large or not, as before. `blog backup` and restore copy big files by row as they copy small ones.

## What was measured

The drill on a throwaway Cloudflare site (61 MB file, admin and API, sha256 compared, backup and
restore) is in the PR.
