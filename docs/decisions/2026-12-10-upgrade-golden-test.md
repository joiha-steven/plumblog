# Upgrade golden test from released versions

Date: 2026-12-10. Issue #649.

No test proved that a real owner's data survives an upgrade item by item. `upgrade.test.mjs`
now starts from each released version in `tools/worker-test/fixtures/upgrade/releases.json`. It
uses the signed release assets (the Worker bundle and the `blog` CLI for the test machine, each
with its sha256 pinned, cached in CI). Nothing is rebuilt from the tag.

The upgrade runs the real code paths. The release's own `blog setup` makes the site, and this
tree's own `blog deploy` upgrades it. Deploy runs its export, its migrations with the
post-migration syncs, generated keys, plan and markers. Both CLIs talk to the CLI tests' fake
Cloudflare API, served by `crates/cli/examples/fake_cf_serve`, whose D1 database is the SQLite
file `wrangler dev` serves. The R2 objects the deploy writes through the API are copied into the
local bucket, and both Workers run with the secrets setup put.

Two things differ from Cloudflare:
- The Worker the deploy uploads goes to the fake. The local Worker serving the site is the same
  build.
- The site runs on a local origin, so the checker compares the origin row by shape.

`golden-check.mjs` snapshots storage and reader output, keyed by object, and reports one line
per differing field. The test proves the checker works with two mutations of a copy of the
site: an image swapped for bytes of the same size, and a post's stored HTML blanked. Each must
be named exactly.

workerd has no fake clock, so the scheduled post is published by moving its time to now. A new
release joins with one entry in `releases.json` (skill `release`).
