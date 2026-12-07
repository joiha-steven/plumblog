# Release notes: one file per bullet until the release

Every PR added its bullet under the same `## Unreleased` group headings of `CHANGELOG.md`, so the
second PR to land always conflicted there, and each conflict cost a merge and a full CI re-run.

Now a change adds one file, `changes/<group>/YYYY-MM-DD-<slug>.md`, holding its one bullet. The
group folder is the heading in lowercase with dashes (`scripts/changelog-groups` keeps the one
list, in release order). `scripts/check-changelog` checks each file: a known group, a dated
lowercase name, exactly one `- ` bullet, no dash or semicolon punctuation. It refuses an
`## Unreleased` section, so an old branch that still writes one is told where bullets go now. At a
release, `scripts/changelog-assemble "X.Y.Z Alpha"` writes the version's section above the newest
one (groups in order, bullets by file name, empty groups left out) and deletes the files; the
opening sentence and the voice pass stay by hand (skill `release`). Same model as `docs/decisions/`.
