# Deploy to Cloudflare button: an orphan `deploy` branch

Date: 2026-12-08. Part 3 of #457. Follows docs/decisions/2026-12-07-self-update-drill.md,
section 6, and docs/decisions/2026-12-08-first-run-setup.md (the owner claims a button site
with `SETUP_SECRET`; the Worker makes its own `WEBHOOK_KEY` and `LIMIT_KEY`).

## Decision

1. **The button points at an orphan branch of this repo, `deploy`:**
   `https://deploy.workers.cloudflare.com/?url=https://github.com/joiha-steven/plumblog/tree/deploy`.
   - The button needs a public repo with a wrangler config at its root and no Rust build:
     Workers Builds has Node only. So the branch holds the prebuilt release bundle.
   - Not a separate repo: one repo keeps one issue tracker, one set of permissions and one
     release job, and nothing else to create, secure or keep in sync. Orphan, so the branch
     shares no history with `main` and its single commit stays small to clone.
   - A branch in the URL is not documented by Cloudflare; `tree/<branch>` is the documented
     form for a subdirectory. Only the owner's real click proves it (below).
2. **What the release writes.** Publishing a release (`release: published`) runs two jobs in
   `.github/workflows/release.yml`, and nothing else in that workflow:
   - They run only on `joiha-steven/plumblog`, never on a fork, a dry run (`workflow_dispatch`),
     a draft or a pre-release, and only when the tag is the latest release and matches
     `Cargo.toml`.
   - `deploy-verify` (read-only token) downloads the release and takes the sha256 of its
     bundle archive before rustup or cargo run, then verifies the release with `blog update
     --verify` (signature, every hash, the update pack). Crates' build scripts and
     proc-macros run here, so the write token is never on this runner. It hands on that
     sha256 and nothing else: no files.
   - `deploy-branch` holds `contents: write` and builds nothing: it runs git, gh, npm without
     scripts, node and plain bash. The token is set only on the two steps that call GitHub.
     It downloads the archive again and `scripts/build-deploy-branch` refuses it, before
     reading anything from it, unless it hashes to the verified sha256 (`BUNDLE_SHA256`): an
     asset swapped between the two downloads never ships. It builds the tree from that archive
     and this tag's templates; a tree with `.git` files, links or an unexpected top-level entry
     is refused. It makes the lockfile itself (`npm install --package-lock-only
     --ignore-scripts` on the template `package.json`: resolves, runs no package code), and
     `scripts/deploy-branch-guard lockfile` checks it (it parses, names this package and
     version, every package resolves from `https://registry.npmjs.org/` with a sha512
     integrity). Git runs with its own folder outside the tree, no hooks and no fsmonitor
     (PM reviews of #541). Then, in the same step as the push, it checks that the tag is still the
     latest release and that its version is not below the one `bundle.json` names on
     `deploy`. A patch to an old line published after a newer release (GitHub marks it
     latest by default) never moves the branch back. The job's concurrency group
     `deploy-branch` keeps two releases from writing at once (the workflow's group is per tag).
   - It force-pushes one orphan commit to `deploy`.
3. **The tree.** The bundle's `worker/`, `assets/`, `migrations/` and `bundle.json` as they
   are, plus:
   - `wrangler.jsonc` from `release/deploy-branch/wrangler.jsonc`, the output of
     `crates/cli/src/deploy_button.rs` with `@MAIN@` for the main module (a test keeps the file
     equal to the code, so the write job needs no Rust). It
     uses the constants `blog deploy` uploads with (compatibility date, cron, version metadata,
     `RateLimit::all(Plan::Free)`), so the two cannot drift. Defaults: Worker and D1
     `plumblog`, R2 `plumblog-media`. No ids. `no_bundle` with top-level module rules, so the
     same 29 modules are uploaded as `blog deploy` sends. `preview_urls` off.
   - `package.json`: `deploy` runs `wrangler d1 migrations apply DB --remote && wrangler
     deploy`, wrangler pinned to `tools/package.json`'s version, and the `SETUP_SECRET`
     description the button shows. `.dev.vars.example` holds `SETUP_SECRET=`.
   - A short README, LICENSE, NOTICE and a `.gitignore`. Templates: `release/deploy-branch/`.
   - `package-lock.json`, made at release time with `npm install --package-lock-only
     --ignore-scripts` (resolves, runs nothing). Every install of one release gets the same
     wrangler and the same transitive packages, each with its integrity hash.
4. **Left out on purpose:** `PLUMBLOG_SITE_ID`, `CF_ACCOUNT_ID` and `CF_SCRIPT_NAME`. They name
   one site and one account, which the branch cannot know. Without them the admin updater
   says to run `blog deploy` once, and analytics stay off. Turnstile stays off as well.

## Trade-offs

- **A button site does not follow releases.** The clone in the owner's GitHub keeps the
  release it was made from. Updates go through `blog setup` and `blog deploy` once, then the
  admin updater, as the README says.
- **Rate-limit counters** take their namespace from the default name, not a per-site marker.
  Two button sites on one account would share counters (the Worker name must differ, but the
  namespace does not). A later `blog deploy` moves to the site's own marker.
- **Migrations run before the Worker exists the first time.** That needs D1 to exist first,
  which the button does when it provisions. A hand-run `npm run deploy` on a config without a
  `database_id` stops at the migrations with wrangler's own message.

## Proof

- `scripts/build-deploy-branch-test` (run by `scripts/check`): a fake bundle, as a folder and
  as an archive, gives the same tree with every file and key; a non-empty output, a bundle
  without migrations and an archive with `..` paths are refused. The guard: 0.1.5 after
  0.2.0 and 0.9.0 after 0.10.0 are refused, a re-run of the same version passes. Lockfiles
  with a foreign or look-alike registry, no integrity, another version, or not JSON are
  refused; a bundle (folder or archive) holding `.git` files is refused. An archive whose
  sha256 is not the given one is refused before it is read, with no output written. The
  workflow's shape: the verify job uploads no files, the write job downloads none, makes and
  checks the lockfile, passes the verified sha256 and never runs cargo or rustup.
- PM reviews of #541: the write token off every runner that builds, the downgrade race, the
  lockfile, the write job trusting nothing of the build job's files, then the archive bound to
  the verified copy by sha256 and the lockfile made beside the token, not handed over.
- `crates/cli/src/deploy_button.rs` tests: the config declares every binding `blog deploy`
  binds, the free plan's 30 and 300 per 60 s, and no id or site value; the checked-in
  template is its output.
- Dry run on the free account, 2026-12-08 (logs kept with the owner's measurements). The
  v0.1.1 bundle from this branch, the tree from the script, then by hand what the button does:
  drill names, D1 and R2 created and the D1 id written, `SETUP_SECRET` put, `npm install`,
  `npm run deploy` (33 migrations and the deploy, 24 s). No `blog setup`, no `blog deploy`.
  - `/healthz`, `/`, `/admin/` and `/admin/setup` answered 200; both rate limits, D1, R2,
    assets, version metadata and the cron were bound.
  - A weak secret refused even its exact value with `setup.secret_weak`.
  - With a strong secret: a wrong value `setup.invalid`; the right one made the owner (201,
    session set); a second claim `setup.invalid`.
  - Signed in: `/api/auth/me`, the posts list, a new draft and a new webhook (201, with its
    signing secret). D1 then held generated `LIMIT_KEY` and `WEBHOOK_KEY` rows, the Worker
    had `SETUP_SECRET` as its only secret, and `origin` was the workers.dev address.
  - Running `npm run deploy` twice more applied nothing and deployed cleanly.
  - `scripts/drill-teardown`, then the API lists of Workers, D1, R2 and Turnstile held nothing
    named `drill`.
- **Only the owner's real click can prove:** that the button accepts `tree/deploy`, its secret
  form from `package.json`, the clone into a GitHub account, provisioning with the ids
  written back, and the build on Workers Builds (`npm install` with its install-script
  policy, then `npm run deploy`).
