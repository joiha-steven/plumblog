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
  post. Location is still always removed (decision 2026-12-05-strip-gps-from-uploads): the
  Worker cannot read a file this size, so the admin removes it in the browser before splitting,
  and only a signed-in browser session saying `scrubbed: true` may start a picture this large
  (the trust model of the scrubbed single upload, decision 2026-12-07-upload-stream). A token,
  `blog` or MCP is refused for a picture over 20 MiB; it can send a smaller version or a file
  type instead. Video over 20 MiB keeps its video type and plays in `<video>` (range requests already work).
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
   stored are given back, and an object already merged under its key that no item names is
   deleted (see Cleanup).

Only the uploader sees or touches its upload (anyone else gets 404). No SHA-256 is stored for a
file uploaded in parts: the Worker cannot hash 500 MiB within the CPU budget and R2 does not check
a multipart object's whole hash, so a row never carries a hash its bytes were not checked against
(the single upload's rule). A retried import resumes instead of relying on the hash.

## Cleanup

An upload not completed within 24 hours (`api::UPLOAD_PARTS_TTL_MS`) is aborted by the daily
cron run (03:10 UTC, `jobs`, at most 8 uploads a run so the run stays under the Free plan's 50
subrequests): the R2 parts are removed, the bytes of parts never stored are given back, the rows
deleted; finished uploads' rows go after the same 24 hours. So an abandoned upload is gone 25 to
49 hours after it started. The daily run was chosen over the 10-minute one because the JS gate
in `entry.mjs` loads the Worker only when a job is due, and the daily run always passes it.
The cron takes an upload 25 hours after it started (the TTL plus an hour, so no completion can
still be running: `complete` refuses after the TTL). Both the cron and `DELETE` delete an object
merged under the upload's key that no item names, which a completion that merged in R2 and then
failed (D1's daily cap at the item's insert, a failed read of its first bytes) would otherwise
leave forever: the cron finds only rows. The upload's row goes first, then the key is checked, so
a completion running at the same moment never keeps an item without its object: if it writes its
item before the check the object stays, and its mark then finds the row gone and removes both; if
after, its mark fails the same way (`drop_upload` lists every order).
A mark that fails while the upload is still open (a transient D1 error, #463) removes the item but
keeps the merged object: R2 cannot merge the same parts twice, so calling `complete` again finds the
object and finishes, with nothing sent again. `DELETE` and the cron still remove it with the upload.
The item is taken back by one statement that refuses a marked item: another completion may have
marked it, and deleting it would cascade to the upload and then the object under a caller already
answered. If the upload then cannot be read twice, the object is kept and logged as a possible
orphan; nothing sweeps such an object (the cron walks upload rows, `blog media clean` items).
R2's own default bucket rule (abort incomplete multipart uploads after 7 days) is the backstop:
it also covers the parts of an upload whose user was deleted (the rows go with the user, the
reserved bytes stay counted). Tested in `tools/worker-test/media-chunked.test.mjs`.

Edge cases, as built: the same part sent twice at the same moment may leave D1 the losing send's
etag, and R2 then refuses the merge. The binding does not say which part, so `complete` answers 409
with every part `missing` (`GET` still lists them all: each part sent again replaces its row); the
admin then sends every part again and completes, at most twice, then shows the usual failure. Rare,
and it costs one re-send of the file, never a stuck upload. Bytes of an object refused at
`complete` (wrong type, wrong size) stay counted for the day, as for any stored-then-removed
object. Error answers carry `error` and `field` (and `missing` ranges at `complete`); the detail
(the expected part size, "use POST /api/v1/media") is in the Worker log and the API reference.

## MCP, backup

MCP has no upload tool (a JSON-RPC message cannot carry file bytes), so it refuses every upload,
large or not, as before. `blog backup` and restore copy big files by row as they copy small ones,
streaming through a file (never whole in memory) up to the 5 GiB stored-object cap. The Cloudflare
REST API takes at most 300 MiB in one object PUT (measured 2026-12-07 on a real bucket:
314,572,800 bytes 200, one byte more 413), so `blog restore --media` sends a bigger file as an
R2 multipart upload through the S3 API (parts of 64 MiB, signed with S3 credentials Cloudflare
derives from the same API token: its id and the SHA-256 of its value; a failure aborts the upload),
then reads it back and compares SHA-256 as for any file. Reads have no such limit. A dump carries no rows of
`media_uploads` and `media_upload_parts` (`NO_ROWS`, also `SELF_PRUNING` on restore): an upload in
progress names an R2 multipart upload that exists only in the source bucket, so on another bucket
it could never finish. The user uploads again; the source's parts are aborted by its own cron.

## What was measured

Drill on a throwaway Cloudflare site (2026-12-07, free-plan limits on, version 55bb9bed):
- API: a 61,000,016-byte PDF in 6 parts, 15 s from start to complete; read back with the same
  SHA-256. Admin (Chrome): a 59,308,372-byte JPEG with GPS, "Attach as a file", 6 parts, 12 s;
  stored as `application/octet-stream`, served as an attachment, GPS gone, pixels identical.
- Every request ended `ok` (no memory or CPU outcome). CPU per part 6-16 ms warm (32 ms on a
  cold start), complete 22-52 ms; for comparison an alt-text edit on the same site took 9-42 ms.
  The Worker never holds a part, so memory does not grow with the file.
- Failure paths on real R2: missing part 409 `missing [[2,2]]`, GET shows `done`, wrong size and a
  part past the end 400 with a log line, a part sent twice harmless, a token sending a picture 403.
  The daily cap counted exactly the three files' bytes.
- `blog backup` copied 120 MB in 11 s at 17.6 MB peak memory; after deleting both objects,
  `blog restore` and `blog restore --media` put them back (25 s, 16.6 MB) through the REST API's
  single PUT, and both read back with the original SHA-256. Then the site was torn down.
- A second drill (version ac998720, with the review fixes): a 419,430,416-byte file in 41 parts
  in 69 s through the API; `blog backup` 23 s at 17.2 MB peak; after deleting the object,
  `blog restore --media` sent it through R2's S3 API in 7 parts of 64 MiB with keys derived from
  the deploy token, 40 s at 17.8 MB peak; it read back with the original SHA-256. Torn down.
