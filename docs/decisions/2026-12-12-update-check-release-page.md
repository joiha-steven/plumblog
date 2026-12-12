# The update check falls back to the release page

Status: Accepted

Date: 2026-12-12. Follows 2026-12-08-update-site-count.md.

## Why

On the demo, v0.1.2's Settings > Update said it could not check. The Worker's call to
`api.github.com/repos/.../releases/latest` got HTTP 403 (the request carries a User-Agent; it is
GitHub's 60 per hour limit per address, which Cloudflare's Workers share: from a probe Worker the
answer was "API rate limit exceeded" with `x-ratelimit-remaining: 0`, after other Workers had used 40 of the 60), and the counter service was not
deployed, so there was no other answer.

## Decision

- When the API gives no usable answer, the Worker asks `https://github.com/<repo>/releases/latest`
  without following the redirect, and reads the tag from its `Location` (same repository, `/tag/vX.Y.Z`
  only). The answer is as untrusted as the API's: only the tag is read, and every file URL is built
  from it, so the signature, SUMS, hash, downgrade and `min_from` checks are unchanged.
- That answer has no date and no notes (`published_at` 0, empty notes); the admin hides the date and
  shows the release page link. The API stays first, so notes appear whenever it answers.
- Both failing is still `github_unreachable`.
- The counter stays undeployed until the owner decides; the check works without it.
