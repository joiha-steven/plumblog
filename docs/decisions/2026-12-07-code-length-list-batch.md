# Code-length list: shrinks are lowered in a daily batch

`tools/code-length.txt` became the merge-conflict hotspot: the check demanded each listed number
equal the current size, so every PR that shrank a listed file rewrote its line, and neighbouring
lines collided (one PR conflicted three times in a row on that file alone).

Now `scripts/check-code-length` fails only on growth: an entry longer than its number, or anything
over a limit that is not listed. An entry that shrank, or is no longer over its limit, prints
`check-code-length: NOTE stale list entries` (and a GitHub notice in CI) with the command to fix it,
`scripts/check-code-length --write`, which the PM runs in the daily worklog PR. A PR edits the list
only to add or raise an entry, which still needs a `# why:` line (checked against `origin/main`'s
list, failing closed in CI).

Trade-off: until the next batch, a file that shrank may grow back to its old number unreviewed. The
slack is bounded by that number; growth past it still fails. Rejected: one file per entry (about 50
files, and the `# why:` comparison with main gets harder); a baseline from main's copy of each file
(scans main's sources on every check for the same result).
