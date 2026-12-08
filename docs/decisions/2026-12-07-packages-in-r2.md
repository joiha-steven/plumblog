# Themes served from R2, swapped without a deploy

Date: 2026-12-07. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456, step 2.

**Decision.** An installed theme lives in the media R2 bucket under `packages/` and is made
active by one D1 batch, with no Worker deploy:

- Assets are content-addressed blobs, `packages/blobs/<sha256>`. The upload is refused unless the
  body hashes to its key. The theme document (today's `theme.json`, with every asset's sha256)
  is `packages/theme/<author>/<name>/<version>-<hash16>.json`. It is written only after every
  blob it lists is present and its own hash checks out, so a half-uploaded theme can never be
  activated.
- Migration 0033 adds `site.theme_package` (`<id>@<version>#<hash16>`, NULL for none) and a
  `packages` table (kind, id, version, hash, status active, previous or installed). Migration
  numbers: 0033 is this one, 0034 is reserved for prefix redirects (#450), and 0035 for core
  update if it needs one.
- Activation and rollback are one D1 batch: statuses, `site.theme_package` and
  `content_version` move together. Rollback is activating the previous version.
- The page cache tag is `-p<hash16>` while an R2 theme is active. `entry.mjs` reads it in the
  `SELECT content_version FROM site` it already runs on every request, so a cache hit costs no
  extra call.
- The Worker keeps one `theme_package` value and its loaded theme per isolate: a request with
  the same value costs one string compare; a new value (an activation or a rollback) is read
  from R2 and loaded once. (Keeping two saved rollbacks a read but cost 659 B of wasm gzip.)
  Assets are served at `/_pkg/theme/<author>/<name>/<version>-<hash16>/<path>`, only for paths
  the document lists, with `immutable` caching and `nosniff`.
- Any failure (a missing object, a bad document, an API range that leaves this blog out)
  renders the bundled theme and logs `theme.package_invalid`, never a 500.
- No R2 sweep touches `packages/`. Backup and restore carry it with the `packages` table.
- The admin API (uploads, install, activation, the list) is the lazy JS module `packages`
  (`crates/worker/js/packages-api.mjs`, loaded only on `/api/v1/packages*`). The wasm keeps
  one step of an install: it loads the document as the site would (`Theme::load`: templates,
  options, styles, the `api` range), which only the Rust theme engine can do, so a theme that
  cannot run is never stored.

The bundled theme and the deploy-based `blog theme push` keep working unchanged while no R2
theme is active. Plugins from R2 follow as step 2b.

**Why.**
- One-click install and update need a swap the Worker can make by itself. Workers static assets
  change only with a deploy.
- Content-addressed blobs make verification trivial (the key is the hash), share unchanged
  fonts between versions, and make every asset URL immutable.
- Reading the tag in the query the cache already runs keeps reader hits at today's cost.

**Not chosen.**
- The admin API in Rust: 14,118 B more wasm gzip (measured by stubbing the handlers out),
  paid by every cold start of every page, for routes an owner calls a few times a month.
- A KV namespace or a new binding for the active theme: it needs a deploy to add and a second
  read per request.
- Assets at version paths instead of by hash: a re-upload of the same version could serve
  stale bytes from the edge cache.
- Moving `blog theme push` to R2 at once: it changes a working path. `blog theme install`
  arrives beside it, and push can follow once install is proven.
