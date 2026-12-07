# Releases ship a prebuilt update pack, checked by one no-I/O crate

Date: 2026-12-07. Issue #457; measurements in `2026-12-07-self-update-drill.md`.

The admin updater runs inside the Worker, one request per step. The free plan gives a request
about 10 ms of CPU. The drill measured the release bundle as shipped (`.tar.gz`): gunzip, tar
parsing and hashing cost 77-246 ms per update, and Cloudflare's asset hashes (SHA-256 of base64
plus the extension) another ~100 ms. With a pack built at release time every step stayed at or
under 9 ms except asset upload batches (5-13 ms for 5 files), and the 4 MB wasm upload took 6 ms
because the Worker only streams byte ranges.

So each release also ships `plumblog-update-vX.Y.Z.blob` and `plumblog-update-vX.Y.Z.json`, both
listed in the signed `SHA256SUMS`:

- the blob holds the Worker modules and migrations raw, then every asset already in base64 (the
  asset upload API accepts only base64), back to back in a fixed order;
- the index (`"format": 1`) gives each part's offset and length, each asset's Cloudflare hash,
  size and content type, `_headers`, the compatibility date, the commit, the blob's SHA-256 and
  `min_from`, the oldest version whose updater may install it (`0.1.2`, the first with one).

R2 checks the blob's SHA-256 on upload, so the Worker never hashes it; the index is small enough
to validate in a request.

The parsing lives in `crates/release` (minisign files, `SHA256SUMS`, the pack index), with no
I/O and no crypto backend, so `blog` (ring) and the Worker (WebCrypto, async, no `ring` in the
wasm) run the same checks, and signed theme zips can reuse the signature parser. `blog-release
pack` builds the pack and re-verifies it from disk; `blog update --verify <dir>` checks a
downloaded release folder offline, including the pack against the bundle, byte for byte.

Rejected: unpacking the `.tar.gz` in the Worker (over the CPU limit by 10-25 times); a second
signature on the pack (the signed `SHA256SUMS` already covers it, one trust root is simpler);
JSON with the assets inline (the base64 would be parsed on every step, not range-read).
