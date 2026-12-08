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
2. **What the release writes.** Publishing a release (`release: published`) runs the job
   `deploy-branch` in `.github/workflows/release.yml`, and nothing else in that workflow:
   - It runs only on `joiha-steven/plumblog`, never on a fork, a dry run (`workflow_dispatch`),
     a draft or a pre-release, and only when the tag is the latest release and matches
     `Cargo.toml`. An older patch published later never rolls the branch back.
   - It downloads the release, verifies it with `blog update --verify` (signature, every hash,
     the update pack), then runs `scripts/build-deploy-branch` on that bundle archive.
   - It force-pushes one orphan commit to `deploy`. Only this job has `contents: write`.
3. **The tree.** The bundle's `worker/`, `assets/`, `migrations/` and `bundle.json` as they
   are, plus:
   - `wrangler.jsonc` from `blog-release deploy-config` (`crates/cli/src/deploy_button.rs`). It
     uses the constants `blog deploy` uploads with (compatibility date, cron, version metadata,
     `RateLimit::all(Plan::Free)`), so the two cannot drift. Defaults: Worker and D1
     `plumblog`, R2 `plumblog-media`. No ids. `no_bundle` with top-level module rules, so the
     same 29 modules are uploaded as `blog deploy` sends. `preview_urls` off.
   - `package.json`: `deploy` runs `wrangler d1 migrations apply DB --remote && wrangler
     deploy`, wrangler pinned to `tools/package.json`'s version, and the `SETUP_SECRET`
     description the button shows. `.dev.vars.example` holds `SETUP_SECRET=`.
   - A short README, LICENSE, NOTICE and a `.gitignore`. Templates: `release/deploy-branch/`.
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
  without migrations and an archive with `..` paths are refused.
- `crates/cli/src/deploy_button.rs` tests: the config declares every binding `blog deploy`
  binds, the free plan's 30 and 300 per 60 s, and no id or site value.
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
