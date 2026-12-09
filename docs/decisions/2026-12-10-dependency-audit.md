# Dependency audit (issue #653, item 1)

Context: nothing checked the dependency tree for known advisories or licenses. The first run found
three serde_json advisories (one a stack overflow on untrusted JSON) and a yanked serde on main; this
change bumps both.

- **Tools.** Rust: cargo-deny, pinned by version and sha256 per platform in `scripts/deps-audit`
  (prebuilt binary in `target/tools`, no `cargo install`), config `deny.toml`. npm: `npm audit` on
  `tools/package-lock.json`, filtered by `tools/deps-audit-npm.mjs`.
- **The whole npm tree, not `--omit=dev`.** Every package in `tools/` is a devDependency, yet
  CodeMirror, Lezer and the AVIF encoder ship in the admin bundle, and the wrangler pinned there is
  the one owners deploy with (`scripts/build-deploy-branch`). High and critical fail; lower is
  printed. `release/deploy-branch` has no lockfile of its own: it is covered through tools/.
- **What runs where.** On every PR, in the required `check`: licenses, bans and sources. Advisories
  only when the change touches a `Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json` or
  the audit's own files, so a PR that adds or bumps a dependency cannot add a known-vulnerable one,
  while a new upstream advisory never turns every open PR red at once (six sessions work in
  parallel). A release checks every advisory. `audit-nightly.yml` checks main every night and on a
  finding opens or comments on one issue labelled `security`, fixed in one PR.
- **Exceptions say why.** Every `deny.toml` exception (advisory ignores, ban skips and denies,
  license exceptions) must be a table with a non-empty `reason`; the file is parsed as TOML
  (Python `tomllib`, 3.11+), so no spelling slips past (`scripts/deps-audit-test`, run by
  `scripts/check`). A `tools/audit-allow.json` entry without `why` fails too, and one that no
  longer matches anything fails, so the list only shrinks.
- **A fetch failure is never a pass.** If cargo-deny, the crates, the RustSec database or the
  npm registry cannot be fetched, the script exits 2 with "NOT CHECKED ... this is not a pass":
  the job is red, and the nightly run opens no issue for it. Everything is fetched first and the
  advisory check then runs `--offline`, so a network error never comes out as a finding (exit 1).
  The cargo-deny tarball's sha256 is checked on every run, not only on download.
- **Licenses.** The allow list is only what the tree needs today (each one removed and the check
  rerun), all compatible with AGPL-3.0-only. A new license is added in the PR that brings it.
