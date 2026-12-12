# The deploy branch can be built by hand for a released tag

Status: Accepted

Date: 2026-12-12. Follows 2026-12-08-deploy-button.md.

## Why

v0.1.2's `deploy-branch` job failed: its bundle holds `worker/.gitignore`, which `worker-build`
writes and the job refuses ("bundle holds .git files"). The job runs the scripts of the tag, and a
published release is never re-tagged, so a re-run fails the same way.

## Decision

- `workflow_dispatch` takes an optional `deploy_tag`. With it, only `deploy-verify` and
  `deploy-branch` run, on main's scripts: the release is verified as `blog update` does, its
  bundle is hashed against the signed `SHA256SUMS` first, and the tag must still be the latest
  release (the forward-only guard is unchanged). Without it a dispatch is the dry run as before.
- `build-deploy-branch` deletes `worker/.gitignore` from an archive before its `.git*` check, and
  nothing else: any other git file, or the same file in a folder, is still refused. Newer bundles
  never hold it (`build-bundle` strips it, `package-release` refuses it).
- The tree's `bundle.json` is the signed one, so it still lists that file.
