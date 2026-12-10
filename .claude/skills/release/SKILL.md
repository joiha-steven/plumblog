---
name: release
description: Cut a plumblog release vX.Y.Z - dry run, release PR (version and CHANGELOG), tag, approve the signing job, fix the draft's notes, publish, verify. Use for every release. Pushing the tag and publishing need the owner's explicit OK each time.
---

# Cut a release

What a release contains and why: `docs/architecture/release.md`. The workflow is
`.github/workflows/release.yml`: a tag `vX.Y.Z` on main builds, signs and uploads a DRAFT release.
`workflow_dispatch` is a dry run: it builds everything, signs nothing, creates nothing.

Two steps are never yours to decide: pushing the tag (4) and publishing (7). Ask the owner, by
the PM, and quote the answer. A pushed tag or a published release is public at once.

## 0. Once, before the first release (the owner)

- `release/minisign.pub` holds `PLACEHOLDER` until the signing key exists, and the workflow refuses
  a tag push until then: `grep -qx PLACEHOLDER release/minisign.pub && echo "no key yet"`.
- The owner makes the `release` environment, then the key, in that order: `docs/architecture/release.md`,
  "Making the signing key". Check the environment exists:
  `gh api repos/joiha-steven/plumblog/environments -q '.environments[].name'` prints `release`.
- The secret never passes through a session: the owner pastes it into GitHub.

## 1. Dry run on main

```sh
gh workflow run release.yml --ref main
gh run list --workflow release.yml -L 1            # note the run id
gh run view <id> --json status,conclusion,jobs -q '.jobs[]|.name+" "+.conclusion'
```

Wait for the notification, never poll in a loop. `verify`, `check`, `bundle` and the five `cli`
jobs must be green (`release` is skipped on a dry run). The full run took 16 minutes on 2026-12-05.
A failure is fixed through a normal PR (skill `land-pr`) and the dry run repeated.

## 2. Release PR

On a fresh branch off main (skill `land-pr`):

- `Cargo.toml`, `[workspace.package] version = "X.Y.Z"`; then `cargo check -p plumblog-cli` so
  `Cargo.lock` follows. Skip if main already has that version (0.1.0 did).
- `CHANGELOG.md`: `scripts/changelog-assemble "X.Y.Z"` (`"X.Y.Z Alpha"` while the version is
  0.x) turns every `changes/<group>/*.md` into the new section and deletes them; commit both.
  Then edit the section into the release notes:
  - Open with one or two sentences on the biggest change, written for the owner.
  - Groups in this order, empty ones left out: New, Improved, Fixed, Before you update, Known
    issues, For theme and plugin authors, For contributors. Move each bullet to the group it belongs in. A fix says what the
    owner saw before and what happens now.
  - Renderer changed since the last tag (`git diff vPREV -- crates/markdown/src`, output not
    tests)? Then Before you update says to run `blog posts rerender` after `blog deploy`, or
    saved posts keep the old rendering until their next edit.
  - Voice: native American English, plain words, short sentences, numbers instead of adjectives,
    no dashes or semicolons, no AI tells (skill list in `CHANGELOG.md`'s header). Read it aloud.
  - `scripts/check-changelog` must pass. It checks the groups and the punctuation, not the voice:
    that is the PM's read before approving the release PR.
- Land it. The tag must point at a commit on main that has this version, or `verify` fails.

## 3. Dry run again on the merged main (step 1)

## 4. Tag (owner's OK)

```sh
git fetch -q origin
git log -1 --format='%H %s' origin/main            # the release PR's merge
git tag -a vX.Y.Z origin/main -m "vX.Y.Z"
git push origin vX.Y.Z
```

Never move, delete or re-push a tag that reached GitHub. A wrong tag: ask the PM.

## 5. Approve the signing job

`verify`, `check`, `bundle` and `cli` run first. The `release` job then waits for the required
reviewer of the `release` environment: the owner approves it in the run's page (Review
deployments). It signs `SHA256SUMS`, checks the signature with the real minisign, attests every
file and creates the draft, titled `vX.Y.Z Alpha` while the version is 0.x.

## 6. Check the draft

```sh
gh release view vX.Y.Z --json isDraft,isPrerelease,name,assets -q '.isDraft, .isPrerelease, .name, (.assets[].name)'
```

Expect: draft true, pre-release false, 10 files (the bundle, the update pack
`plumblog-update-vX.Y.Z.blob` and `.json`, five `blog-vX.Y.Z-<target>` archives, `SHA256SUMS`,
`SHA256SUMS.minisig`). Never tick "pre-release": `blog update` reads
`/releases/latest`, which skips pre-releases (decision `2026-12-05-alpha-label`).

Replace the generated notes with the CHANGELOG section:

```sh
git fetch -q origin tag vX.Y.Z    # the notes come from the tagged commit, not your checkout
git show vX.Y.Z:CHANGELOG.md | awk -v h="## X.Y.Z" 'index($0,h)==1{on=1;next} on&&/^## /{exit} on' > notes.md
gh release edit vX.Y.Z --notes-file notes.md && rm notes.md
```

## 7. Publish (owner's OK)

```sh
gh release edit vX.Y.Z --draft=false --latest
```

## 8. Verify

```sh
gh api repos/joiha-steven/plumblog/releases/latest -q .tag_name     # vX.Y.Z
gh release download vX.Y.Z -p 'blog-vX.Y.Z-aarch64-apple-darwin.tar.gz' -D "$(mktemp -d)"
gh attestation verify <that file> -R joiha-steven/plumblog
```

Unpack it and run `blog --version` (prints X.Y.Z) and `blog update --check` from a folder with an
older `blog`. Then check the whole release as the admin's updater will see it:
`gh release download vX.Y.Z -D <empty dir>` and `blog update --verify <that dir>`. Tell the PM the release URL and these outputs.
Publishing also runs `deploy-branch` (decision `2026-12-08-deploy-button`): after `git fetch -q origin deploy`, `git log -1 --format=%s origin/deploy` reads `plumblog vX.Y.Z, built from <sha>`. Never push that branch by hand. Then add the release to the upgrade matrix: a PR adding its entry (the bundle's and each CLI target's SHA256SUMS hash) to `tools/worker-test/fixtures/upgrade/releases.json`.

## Something went wrong

- Before publishing: delete the draft (`gh release delete vX.Y.Z`), then ask the PM before touching the
  tag. Fix through a PR and cut the next patch version rather than reusing a tag.
- After publishing: never edit the files of a published release. Ship X.Y.Z+1.
