# Upload CPU: the browser scrubs, the Worker streams the body to R2

Date: 2026-12-07. Status: accepted by the owner on 2026-12-07 (yes, let the browser do it). Issue #347.

## What was measured

On a real Worker (Workers Paid, so nothing was killed; the free-plan limit of 10 ms a request could not be
tested there). p50 cpuTime in ms for 2.9 / 7.9 / 16.3 MB JPEG and 20 MB PNG:

| stage | 2.9 MB | 7.9 MB | 16.3 MB | 20 MB PNG |
|---|---|---|---|---|
| body read into a JS buffer (`array_buffer`) | 8 | 10 | 24 | 22 |
| + copy into wasm | 8 | 15 | 26 | 21 |
| JS buffer straight to R2 | 7 | 12 | 31 | 37 |
| body streamed to R2, never read | 4 | 3 | 3 | 4 |
| whole upload (sniff, scrub scan, R2, D1) | 19 to 33 | 24 to 34 | 48 to 54 | 70 to 78 |

The cost is the runtime buffering the body (about 1.4 ms per MB), which any server-side look at the bytes
pays. Hashing is not in the Worker (the client sends the sha256). Only not reading the body gets under 10 ms.

## Rejected

- **A JPEG head-peek** (decide from the first ~64 KB, stream the rest). `image_strip::jpeg` walks the whole
  file on purpose: metadata after the first scan, further images (Ultra HDR gain map, Multi-Picture preview)
  and trailers (motion-photo video, vendor blocks) can carry location. A clean head proves nothing.
- **Copy less on the server** (return patches, keep the JS buffer). It would cut only the copy back out, 15 to 25%,
  leaving 3 MB and up over 10 ms, for a change in the privacy path. Not built.
- Scrub after the upload (queue or `waitUntil`): free-plan CPU counts it too.

## Decision

1. **The admin scrubs in the browser** with the Worker's own `image_strip` (`Mode::Location`), compiled to a
   tiny wasm module (`crates/strip-wasm`, no `wasm-bindgen`, one C ABI, not linked into the Worker) and run in
   a worker of its own (`web/admin/src/scrub/`), fetched on the first upload only. The same code, not a port;
   `crates/strip-wasm` tests that it returns the bytes the server path returns.
2. **It uploads with `scrubbed=true`** (hash of the scrubbed bytes in `sha256`, required). The Worker stores such
   a body without reading it: it streams the request body to R2 (R2 checks the sha256), reserves the day's bytes
   from `Content-Length`, and writes the row as for any upload. It does not sniff the type or the size either:
   the declared `mime`, `width` and `height` are taken as sent.
3. **Who may say it**: only for a picture type (a PDF, Office file, ZIP, video or text is 400 on `scrubbed`, since
   those are sniffed and capped on the full path), and only a signed-in browser session (an owner or a writer), never an API token, so never MCP
   or `blog` (403 on `scrubbed`, nothing stored); never while anonymity mode is on, which needs the whole-file
   rebuild (409 on `scrubbed`, nothing stored; the admin then sends the file again without the flag and stops
   scrubbing for the page's lifetime). Everything without the flag, old admin tabs included, takes the server
   path unchanged: walked in full in both modes, never stored unscrubbed, an unwalkable file refused (400).
4. **A file the browser cannot prove clean** goes the old way, without the flag: one it cannot walk, no worker,
   a type the module does not know, or bytes that are not the type the file name claims (the type comes from
   the name, and `Mode::Location` calls a GIF clean unread, so a JPEG with GPS named `.gif` would keep its
   location; the module checks `sniff(bytes) == type` first). The server walks it, sniffs it and refuses what
   it cannot prove clean (400). The module also checks the size the browser decoded against the header (turned
   a quarter only for JPEG and AVIF, as on the server), so a PNG with an EXIF turn still gets the server's 400.
   An empty scrubbed body is refused 400 as well.
5. **Accepted trade-off**: a browser that claims `scrubbed=true` over an unscrubbed file is believed (tested and
   documented, `media-scrubbed.test.mjs`). It leaks only that uploader's own photo metadata, and can store
   bytes that are not the declared image type under an image type (media is served with the declared type, `nosniff`
   and `Content-Security-Policy: sandbox`, so a reader never runs them).

## Expected on the free plan

A scrubbed upload costs about 4 ms CPU at any size (measured with a stream to R2), plus auth and the D1 rows.
The client-side scrub costs the writer a little time (a walk of the file, off the main thread), not the Worker.

## Re-measured on the built branch

Throwaway Worker (Workers Paid), 12 uploads per cell, `cpuTime` from `wrangler tail`, p50 / p90 in ms. "Old" is
the server path (no flag, API token); "scrubbed" is the browser path (session cookie, `scrubbed=true`).

| File | Old p50 / p90 | Scrubbed p50 / p90 |
|---|---|---|
| JPEG 3 MB | 18 / 24 | 5 / 7 |
| JPEG 8 MB | 26 / 36 | 5 / 8 |
| JPEG 17 MB | 54 / 80 | 6 / 8 |
| PNG 19 MB | 79 / 87 | 8 / 9 |

The old path grows with size; the scrubbed one stays flat and under the 10 ms free-plan limit. Teardown
printed all four `gone:` lines (Worker, D1, R2 bucket, Turnstile widget).

## Budget

The scrub module and wasm sit in their own folder, `/admin/scrub/` (about 35 KB gzip together, counted in the encoder
budget of 1.5 MB, never precached), so a test or a deploy rule on the encoder's files never touches them. The shell grows by one upload argument (`budgets/2026-12-07-upload-scrub.txt`).
