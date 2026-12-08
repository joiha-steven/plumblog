# A package's first signed install pins its key

Date: 2026-12-08. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456, step B.

**Decision.** `POST /api/v1/packages/zip` installs a package zip in one request. The first
signed install of an id pins its Ed25519 key in D1 (`package_keys`, migration 0036). From then
on that id installs only when the same key signed it. Another key, an unsigned zip or the
unsigned document route is refused with 409 `package.key_changed`, and nothing is stored. An
unpinned id may install unsigned: the row says `signed: false` and the CLI and the admin warn.

- The pin is the public key, not minisign's key id: an author picks the id, so two keys can
  share one.
- No route removes a pin. A real key change means a new package id. A route that lets the owner
  accept a new key needs a screen that says what that means, and that belongs with the admin
  (step C or later), not here.
- The pin is checked first, before anything else, even for a version already installed. It is
  checked again in the D1 batch that writes the row, as `NOT EXISTS` on another key, so two
  installs racing with different keys cannot both land. The pin itself is written in that batch
  only when this content's row stands signed after it: a row an unsigned install wrote first
  never gets a key pinned beside it. A signed install of content already installed unsigned
  marks that row signed and pins its key.
- The zip never passes through the wasm. The route's body is a stream (`Body::Stream`).
  `Content-Length` is checked against 25 MiB before the body is touched, and the module counts
  the stream again. Only the document (at most 257 KiB) comes back to the wasm, which loads it
  with the theme engine as for the document route. A 25 MiB buffer in wasm memory would stay
  for the isolate's life.
- A document stored for an install whose row is not written (a D1 failure, a lost race, a pin
  that changed in between) is deleted again, unless a row of the same content names it. An
  install of the same content can commit between that check and the delete, so the deleting
  install checks the row again after the delete and puts the bytes back if it came, and every
  install that writes its row checks its document afterwards and puts it back if it is gone. A
  retry of a version already installed checks its document too and puts it back.
- Any future route that removes an installed version (uninstall) must keep this safe: delete the
  row first and the document after, and expect a concurrent install of the same content to put
  the document back (its post-commit check) or to keep it (`forget` sees the row). Never delete a
  document while a row names it.

**Why.** Trust on first use is all a self-hosted blog can do without a central registry. It
still stops the case that matters: someone who gets a zip onto the owner's screen cannot replace
a theme the owner installed from its author.

**Rejected.** Refusing unsigned zips outright: themes are often made by the owner, and a key
would be a hurdle with nothing to protect. Pinning by key id: an attacker can pick the id.
