# Uploads on a real Free plan: the limit, and a Worker left dead

Date: 2026-12-08. Issue #347. Follows 2026-12-07-upload-stream.md, whose numbers came from a
paid account that never stopped a request.

## Measured

A throwaway site on an account Cloudflare itself calls Free (it refuses `limits.cpu_ms` with
error 100328). `cpuTime` from `wrangler tail`, 15 uploads per row, the client's `sha256` sent.
"Server" is a token upload: the Worker reads and scrubs the file. "Admin" is a signed-in
browser sending `scrubbed=true`: the body streams to R2 unread.

| File | server, killed | server p50 / p90 ms | admin, killed | admin p50 / p90 ms |
|---|---|---|---|---|
| JPEG 3 MB | 0 | 23 / 33 | 0 | 9 / 13 |
| JPEG 3 MB, GPS | 0 | 29 / 39 | | |
| JPEG 8 MB | 0 | 39 / 49 | 0 | 8 / 13 |
| JPEG 8 MB, GPS | 0 | 54 / 59 | | |
| JPEG 17 MB | 0 | 84 / 102 | 0 | 9 / 11 |
| JPEG 17 MB, GPS | 5 of 15 | 101 / 121 | | |
| PNG 19 MB | 15 of 15 | stopped at 10 | 0 | 7 / 11 |
| PNG 19 MB, GPS | 14 of 15, 1 error | stopped at 10 | | |

- The 10 ms limit is not a hard cut: a request far over it usually succeeds. Cloudflare stops
  requests (HTTP 503, `exceededCpu`) once heavy ones keep coming, so the same file can pass
  alone and fail in a batch (18 of 20 large PNGs passed later the same day).
- Over every run: server uploads of 3 to 8 MB, 0 of 237 killed, 100 of them straight after a
  burst that was killing large ones. Server uploads of 17 to 19 MB, 156 of 536 failed. PDFs
  behave the same (8 MB 0 of 15, 17 MB 1 of 15). Admin pictures, 0 of 61.

## Where the CPU goes

Reading the body into the Worker, then copying it out to R2 (2026-12-07-upload-stream, same
shape here: about 4 to 5 ms per MB). A scrub that changes bytes adds a copy and one hash. No
change on the server path gets a photo of a few MB under 10 ms; not reading the body does, and
the admin already does that. So no further CPU change: the limit is stated instead.

**The limit said to users: 8 MB** for anything the Worker has to read on the Free plan (token,
`blog` and MCP-driven uploads, attached files, and photos while anonymity mode is on). It is
advice, not a cap: larger uploads often work, and a paid plan has no such trouble. The admin
names it when a large upload comes back as Cloudflare's own error page, and under the plan
setting while anonymity mode is on.

## The bug the drill found

After a burst of kills, one Worker instance answered every request that reached it with 500
`Module terminated` (admin, sign-in, API) for over ten minutes. wasm-bindgen marks an instance
dead and schedules a new one from a handler; from the generated code, a CPU kill can interrupt
the handler too (inferred), so the mark stays and nothing replaces the instance. `entry.mjs` now catches that error, sets the flag
worker-build's own shim reads to build a new instance, and repeats a GET or HEAD (never
another method). Only the instance that failed is marked, so a late failure from one already
replaced does not reset the new one. The writes a GET can make (session renewal, the page
store, the site id, the release cache; writes.rs) are all safe to repeat. Live, after the fix: the state came up once more, the next request was served by a new
instance, and 35 further requests had no such error. A local Worker cannot be killed for CPU,
so the test drives `entry.mjs` against a stand-in (`tools/worker-test/entry.test.mjs`).
