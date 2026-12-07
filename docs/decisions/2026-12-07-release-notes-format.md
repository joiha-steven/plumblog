# Release notes have one fixed format

Date: 2026-12-07.

The owner asked that every release read the same way, in a native American voice, with what is
new first and fixes after, kept apart. The 0.1.1 draft mixed new features, fixes and update notes
in one list.

Every `CHANGELOG.md` section from 0.1.1 on opens with one or two sentences on the biggest change,
then uses these groups in this order, leaving out empty ones: New, Improved, Fixed, Before you
update, Known issues, For contributors. A fix says what the owner saw before and what happens now.
Every bullet sits in a group. The section is copied as is into the GitHub release.

`scripts/check-changelog`, run by `scripts/check`, enforces the groups, their order and the
punctuation (no dash or semicolon punctuation, a common tell of machine-written text). The voice
itself cannot be checked by a script: the PM reads the section aloud before approving the release
PR (skill `release`, step 2). 0.1.0 predates the format and is left as published.

Rejected: Keep a Changelog's Added/Changed/Deprecated/Removed/Fixed/Security (written for
developers, and it has no place for what an update asks of the owner); generating notes from PR
titles (PR titles are written for reviewers, not owners).
