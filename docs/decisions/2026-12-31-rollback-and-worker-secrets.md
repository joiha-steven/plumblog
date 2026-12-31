# Rollback and Worker secrets

Status: Accepted

**Question.** Cloudflare makes and deploys a version for every changed secret, and a version brings
its own secret values back. Which of those versions may `blog rollback` go to, and with which keys?
And how does `blog deploy` store a key while Cloudflare takes none (issue #978)?

**Answer (2026-12-31).**
- A version a secret change made counts as the deploy it runs: `blog` records its own changes; for
  others Cloudflare's version cause, code tag and deployment order must prove it. A missing or
  other answer means unknown, refused as before.
- Old secret values never come back unasked: `--allow-old-keys`, separate from `--allow-older`
  because old keys and old code are different risks. Undoing a failed deploy or rollback is not asked: it
  returns to what served a moment before.
- While the newest upload is not live, a missing key waits in `generated_keys`, the table a button
  install uses, and the deploy goes first. A key the live version has is inherited from it: a new
  one could not open the webhook secrets sealed with it.

Details: `docs/architecture/site-state.md`.
