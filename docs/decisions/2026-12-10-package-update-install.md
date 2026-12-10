# One-click install of a package update

Date: 2026-12-10. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456.

Status: Accepted

**Decision.** The admin installs the update the daily check cached (decision
`2026-12-08-package-updates`) with one click, `POST /api/v1/packages/update` `{kind, id,
accept_unsigned?}`. Themes now; every step takes the kind, and the cache key of a plugin is
`plugin:<id>`, so plugins follow once the check reads them.

- **Only the cached address.** The body names the package, never a URL. The zip's address,
  sha256 and size come from the cache, and the offer is checked again before the fetch: found
  for the version in place (the active one, else the newest installed) and strictly newer than
  it, by `package_index::check`, so a stale cache can never downgrade or reinstall.
- **Same fetch rules as the check.** GET only, nothing of the site sent, `check_update_url` on
  the address and on every `Location`, 3 redirects, at most 4 calls. The answer must declare a
  `Content-Length` equal to the offer's size and at most 25 MiB.
- **Streamed, not buffered in wasm.** The body goes unread to the packages module, which buffers
  zips already; 25 MiB would not fit the wasm's memory comfortably next to a request.
- **Verified before any row.** The module holds the whole zip to the offer's size and SHA-256 before
  parsing it, then to the offered id and version, then reads it as an upload (`blog theme verify`
  rules, signature, the pinned key: 409 `package.key_changed`). The wasm loads the document as
  for an upload. Only then is the row written; a refusal writes no row and no site change.
- **Never another package.** An update keeps the package id: a zip naming another id or version
  is refused (`package.invalid`, `reason` `id` or `version`).
- **Unsigned asks first.** An id with no pinned key is updated only with `accept_unsigned: true`
  (409 `package.update_unsigned`, nothing fetched), as an unsigned upload is used only after a
  question.
- **Activated, so rollback works.** When the replaced version is active, the update becomes active
  through the activation statements and the old version becomes `previous`: Roll back is one
  click. When the owner switched away meanwhile, the update stays installed.
- **A failed download** is 502 `package.download_failed` with the fetch's code as `reason`; the
  whole route is owner session only (a token cannot install code from the internet).
- **Not behind "Allow updates from the admin".** That switch guards changing the Worker's own code
  with the Cloudflare token; this route has the power of uploading a theme zip in the admin.
- **A refused load leaves its files in R2**, as the upload route does; nothing points at them.
