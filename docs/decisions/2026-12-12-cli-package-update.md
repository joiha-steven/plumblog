# `blog theme update` and `blog plugin update`

Date: 2026-12-12. Issue #456 item 5. Builds on `2026-12-10-package-update-install.md`.
Status: Accepted

The admin installs the update the daily check found with one click. The CLI had no way to.

## Decision

- `blog theme update <id>` and `blog plugin update <id>` take that same update. The site's own
  route, `POST /api/v1/packages/update`, stays owner-session only ("a token cannot install code
  from the internet"); the CLI does not use it and no token may.
- The list the token can read (`GET /api/v1/packages`) now also carries the update's `url` and
  `sha256` (public values the check already cached). The CLI downloads the zip on the owner's
  computer, holds it to the listed size and checksum, then sends it through `POST
  /api/v1/packages/zip`, the route `blog theme install <zip>` uses. So it adds no power a token
  did not already have: it is an install of a zip the owner's machine fetched.
- Same rules as an install, so same as the admin: the zip is read here first with the Worker's
  rules; the site pins the author key (another key or unsigned over a pinned id is
  `package.key_changed`); an unsigned update needs `--accept-unsigned`; a plugin version that
  adds outside hosts is refused until `--accept-hosts` names exactly them (`--yes` never
  covers that); a version that was not in use is installed but not switched on.
- `--yes` skips only the question "download, check and install it?". With no terminal and no
  `--yes` the command stops and says so.
- A refused check leaves the site as it was. After a hosts refusal the new version is installed
  but not in use (the admin refuses before installing); the old one keeps serving.

## Not done

Item 2 of #456 (one shared update index) was replaced by the owner's 2026-12-07 rule that each
package carries its own update address; there is nothing to build for it.
