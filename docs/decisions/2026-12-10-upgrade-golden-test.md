# Upgrade golden test from released bundles

Date: 2026-12-10. Issue #649.

No test proved that a real owner's data survives an upgrade item by item. `upgrade.test.mjs` now
starts from each released version: the signed release bundle (not a rebuild of the tag, so no
Rust build and the exact bytes owners run), with its sha256 pinned in
`tools/worker-test/fixtures/upgrade/releases.json` and cached in CI. The bundle builds the sample
blog `fixtures/upgrade/site.json` through its own HTTP API. The upgrade then does what `blog deploy` does,
on the same local D1 and R2: it applies this tree's migrations (recorded in `d1_migrations`, as
the CLI records them) and starts this tree's Worker with the site's same secrets.

`golden-check.mjs` snapshots storage and reader output, keyed by object, and reports one line per
differing field. The test fails on any line. It also proves the checker works: in a copy of the
site, one image is swapped for other bytes of the same size, and the checker must name only
that image.

The scheduled post is published by moving its time to now, because workerd has no fake clock.
A new release joins with one line in `releases.json` (skill `release`).
