# One signed zip for every way a package arrives

Date: 2026-12-08. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456, step A.

**Decision.** A theme or plugin travels as one zip that `blog theme pack` builds. The admin
upload, the one-click update and `blog theme install <zip>` all hand that same file to the
Worker, which reads it with one set of rules.

- Members, flat names only, nothing else:
  - `package.json`: the built document, exactly what `blog theme install` sends today (the push
    document plus `id`);
  - one member per file, named by its SHA-256 (64 lowercase hex);
  - `SHA256SUMS`: one line per member above, in the release format (`crates/release` sums);
  - optionally `minisign.pub` and `SHA256SUMS.minisig`, both or neither.
- Every member is stored, not compressed. Fonts and images are compressed already and the
  document is small. Neither reader needs an inflater, and a zip bomb cannot be built: each
  member's size is its stored size, checked against the caps before anything is copied.
- The layout is strict: no archive comment, no extra fields, no encryption or data descriptors,
  no zip64, members back to back from byte 0 in central directory order, and the central
  directory right after them. So no two entries share bytes and no unlisted bytes are hidden.
- Caps: 25 MiB per zip (a file's own cap), 500 members (the `SHA256SUMS` 64 KiB cap), the
  document at the install cap (257 KiB).
- The signature is minisign (Ed25519, the release key format) over `SHA256SUMS`, with the
  trusted comment `package:<id>\tversion:<version>`, so a signature cannot be moved to another
  package or version. `blog theme keygen` makes an author key; `blog theme pack --key` signs.
- Reading a zip answers the package's id, version, document, files and signer (key id and
  public key), or one named reason. Pinning a signer to a package id is the server's job
  (step B); an unsigned zip reads fine and the caller warns.

**Twins.** The rules exist in Rust (`crates/cli/src/package/`, for `blog`) and in plain JS
(`crates/worker/js/packages-zip.mjs`, for the Worker). One fixture set,
`crates/cli/tests/package-fixtures/`, holds each case's zip and expected answer; both run every
case, as for the updater (decision 2026-12-07-update-js).
Where JS and Rust differ by default, the JS follows Rust, each point with a fixture: text keeps
a leading BOM (`TextDecoder` with `ignoreBOM`, so both refuse it); JSON past 127 levels of
nesting, a lone surrogate or a number past f64 is refused (serde_json's rules); a key repeated
in any object is refused (each side would keep a different copy); members are
checked in name order, so a zip with two faults gets the same reason from both. Every reader
checks the size before reading: `blog theme verify` the file length, the Worker (step B) the
`Content-Length` or the streamed count before it buffers.

**Why.**
- One file and one reader for upload, update and the CLI: no browser build step, no second path
  to get wrong.
- Flat names reuse the release `SHA256SUMS` parser unchanged and remove every path trick
  (`..`, absolute paths, backslashes) at the name rule.
- Stored members keep both readers about a hundred lines and make bombs impossible rather than
  detected.

**Not chosen.**
- Deflate inside the zip: a decompressor in the Worker for no real size gain, plus bomb limits to
  get right twice.
- The theme folder zipped as it is: the browser or Worker would have to run the TOML and theme
  build that only `blog` has.
- A signature over the zip bytes: re-zipping by another tool would break it; signing the sums
  covers every member.
