---
name: deploy-demo
description: Deploy main or a branch build to the public demo (Worker plumblog-test, https://demo-plumblog.stevensdesk.com), check it, and roll back. Use for every demo deploy, A/B build, cron or perf window, or demo backup.
---

# Deploy to the demo

The demo is production: the project's public site. Done this way for #23, #118, #154, #157,
#161 and #165. To measure pages afterwards, see `reader-lighthouse`.

## Before

- **Ask first** only when the owner has not already allowed demo deploys in this session.
  Tokens and accounts on the demo always need the owner's own OK.
- **Warn first.** Message every session measuring on the demo (a cron tail, a CPU or Lighthouse
  run) before you deploy, and again with the new version id after. A deploy restarts the
  isolates and triggers cron work, which spoils their numbers. Hold deploys while one asks you to.
- **Site folder**: the demo's site folder, kept outside the repo and never committed (`SITE`
  below); ask the owner if you do not know it. Run every `blog` command from inside it.
- **Cloudflare token**: export `CLOUDFLARE_API_TOKEN` from the owner's secret store into the
  shell. Never print it, echo it, log it or put it in a URL. Never write where it is kept into
  the repo, a PR or an issue.

## Build and deploy

A `blog` built from source has no release bundle, so `blog deploy` alone stops with
`release.dev_build`. Build a bundle from a clean worktree of the exact commit, and pass it:

```sh
git worktree add --detach ../wt-demo origin/main          # or origin/<branch> for a PR build
cd ../wt-demo && cargo build --release -p plumblog-cli && scripts/build-bundle /tmp/bundle-$(git rev-parse --short HEAD)
ls migrations | tail -1                                   # say if the build brings a migration
cd "$SITE" && /path/to/wt-demo/target/release/blog deploy --bundle /tmp/bundle-<sha> > deploy-<label>.out 2>&1
grep -E 'Migrations|now serves|Smoke|Deployed|Cron' deploy-<label>.out
```

`blog deploy` backs up the database (Time Travel bookmark), applies migrations, uploads,
switches, runs the smoke check (`/healthz` and `/`), and rolls back by itself if that fails.
Record "Version serving the site until now" and the new version id from its output.

For a PR build, check first whether it contains current main
(`git merge-base --is-ancestor origin/main origin/<branch>`) and say so: a build behind main
lacks merged work. For an A/B, compare the PR with its own merge parent, not with a newer main.

## After

```sh
curl -s -D - -o /dev/null https://demo-plumblog.stevensdesk.com/healthz | grep -i x-plumblog-version
for u in / /en/ /sitemap.xml; do curl -s -o /dev/null -w "$u %{http_code}\n" https://demo-plumblog.stevensdesk.com$u; done
```

The demo is read-only for its `demo` login through the Worker secrets `DEMO_MODE` (`1`) and
`DEMO_PASSWORD` (the sign-in page shows it). A deploy keeps them. If the demo bar is gone or the
sign-in page stops showing the login, they were lost: tell the owner, never set or print them
yourself (docs/decisions/2026-12-06-demo-mode.md).

Then send the version id to whoever asked and to the sessions you warned. A PR build stays live
only for its window: put main back as soon as its measurer says done.

## Roll back

- `blog rollback` goes back to the version before the last deploy; `--to <version>` picks one of
  the recent versions. Use `blog theme list` to see which version carries which theme.
- `blog theme rollback --to` takes only versions a theme push made; for a plain deploy use plain
  `blog theme rollback` or `blog rollback`.
- `blog rollback --db <bookmark> --yes` restores the database to a Time Travel bookmark. That is a
  real restore of the live demo: only on the owner's word.

## Backup and restore drill

- `blog backup` writes the database (`.sql`) and the media into `backups/` in the site folder.
  It reads every row, which counts against D1's free daily read limit.
- **Never restore over the demo.** A drill goes to a throwaway site, with the owner's OK. Making
  and removing that site (and checking each resource is gone) is `throwaway-site`
  (`.claude/skills/throwaway-site/SKILL.md`). The restore part on it:
  1. `blog restore <file.sql> --yes --allow-other-site --bundle <dir>`.
  2. Restore does not copy media: upload each file under `backups/media/` to the throwaway
     bucket with `npx wrangler@4 r2 object put <bucket>/<key> --file <file> --remote`.
  3. Compare with the demo: status and `<title>` per page, a hash of `<main>` with hosts
     stripped, and a sample of media URLs answering 200.

## Traps

- Each deploy costs a build of about 3 to 5 minutes. Serialize builds with other heavy work
  (`scripts/check` holds `/tmp/plumblog-check.lock`).
- Tokens from `blog token create` go to the owner's secret store, never to chat, the repo or a
  log. Revoke them (`blog token revoke <id> --yes`) when the work is done; check `blog token list`.
- Clean up test content with the trash (`POST /api/v1/posts/<id>/trash`), not permanent deletes,
  unless the owner asks for a permanent delete.
