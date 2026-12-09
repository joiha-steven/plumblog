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

What still differs from production:
- The Worker that serves the site is this tree's test build under `wrangler dev`. The Worker the
  deploy uploads goes to the fake.
- The deploy's smoke check goes to the fake, as in the CLI's deploy tests.
- Setup gives the site a custom domain, but each Worker serves it on a local URL, so the `origin`
  row points there while a Worker runs. The stored origin is put back before the deploy and
  asserted unchanged straight after it, before the new Worker starts. Snapshots compare it by
  shape.
- The sample's one passkey is written by SQL as the Worker stores it: registering one needs a
  real authenticator.

The CLI asset for the test machine must be pinned in `releases.json`. If it is missing, the
test fails. It never builds the old CLI from source.

`golden-check.mjs` snapshots storage and reader output, keyed by object, and reports one line
per differing field. Stored rows are read whole, every column, so a column the release had and
the upgrade changed is caught without listing it. A setting or column the upgrade adds is a
difference too, unless the test names it with the reason. What is compared, and what is not and
why, is the Upgrade row of ARCHITECTURE's Testing table.

Packages are not covered yet. v0.1.1 has no packages schema, so its site cannot hold a theme package. The
sample installs and activates one whenever the pinned release's schema has `packages`. A second test
builds the sample on this tree's own setup and Worker to prove that path works.

The test proves the checker works with three mutations of a copy of the site: an image swapped
for bytes of the same size, a post's stored HTML blanked, and one revision row deleted. Each must
be named exactly.

workerd has no fake clock, so the scheduled post is published by moving its time to now. A new
release joins with one entry in `releases.json` (skill `release`).
