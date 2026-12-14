# One Cloudflare token, stored by the blog

Status: Accepted

Supersedes `2026-12-14-one-token.md` (issue #908). The owner gives the blog one Cloudflare token, the one `blog setup` gets, and the Worker keeps exactly that token as the secret `CLOUDFLARE_TOKEN`. The updater, the plugin Worker deploy, the plan probe and stats all use it. The blog no longer mints narrow tokens and no longer refuses a token that can manage API tokens. The admin shows the stored token masked, with the permissions it was checked for, and lets the owner replace it.

Why: the owner asked for one token, given once and never asked for again (2026-12-14). Minting narrow tokens made two more secrets to keep in step and still needed the strong token on the owner's computer.

Saving (`PUT /api/v1/update/token`, `remember: true`), in order:

Saving, forgetting and viewing the token need fresh re-authentication (the current password or a passkey assertion, `auth.reauth_required` without), exactly as adding a passkey does: a stolen session cookie alone must not swap or inspect the blog's Cloudflare token.

1. Check the token with reads only: it lists this Worker's secrets, it is active (`/user/tokens/verify`, else `/accounts/{id}/tokens/verify`), it lists the account's D1 databases, and, while stats uses the token (the stats plugin's R2 marker is on, or `STATS_ACCOUNT_ID` or `STATS_READ_TOKEN` is set; an unreadable marker counts as on), it runs `SHOW TABLES` on the Analytics Engine SQL API. Gating on `STATS_READ_TOKEN` alone let a replace after migration drop Analytics silently. A 401 or 403 stores nothing and says which permission is missing (`update.token_needs_d1`, `update.token_needs_analytics`).
2. Write `STATS_ACCOUNT_ID` if missing, then `CLOUDFLARE_TOKEN`. A failed write revokes nothing.
3. Clean up the old minted tokens, by id only, never by listing or searching:
   - Stats: the id in the D1 setting `stats_token_id`; the new token reads that one id and revokes it only if its name is exactly `plumblog <worker> stats` (a settings row restored from another blog's backup carries that blog's id); another name is left alone and named in `old_token_left` (the updater's name wins when both are). Then `STATS_READ_TOKEN` and the setting are deleted.
   - Updater: only if `UPDATE_TOKEN` exists. That token verifies itself under the account to give its id; the new token reads that one id and revokes it only if its name is exactly `plumblog <worker> updater`, the name `blog` gave it. Any other name is a token the owner made: the secret is deleted, the token left alone. Invalid, revoked or expired: the secret is deleted.
   - An old id equal to the new token's own is never revoked. A 404 is "already gone". Any other failure keeps that secret and id for the next save, is named in `old_tokens_kept` and logged without the token.

Reading: `CLOUDFLARE_TOKEN` first; while it is absent, the old `UPDATE_TOKEN` and `STATS_READ_TOKEN`, so a blog from before keeps working. Forgetting runs the updater part of the cleanup first (revoke the minted updater token by id and name, with the token being forgotten), then deletes `CLOUDFLARE_TOKEN` and `UPDATE_TOKEN`. It keeps `STATS_READ_TOKEN` and `stats_token_id`: on a blog from before #908 that token still reads the statistics; the next save revokes it. An updater token it could not revoke is forgotten all the same (keeping its secret would keep a token) and named in `old_token_left` for the owner to delete on the account's tokens page.

Viewing (`POST /api/v1/update/token/view`, a POST only because the proof is in the body; it writes nothing): the stored token's first and last 4 characters and its length, never more; the permission groups Cloudflare lists in the token's own policies, read with the token itself (verify for its id, then `GET .../tokens/{id}` where it verified), never guessed from probes; `permissions_unread` (`refused`, `inactive`, `unreachable`) when they cannot be read; and per group of `cloudflare::ONE_TOKEN_GROUPS` (crates/model, required or optional) whether it is there, plus the groups beyond them. The cron's stats gate opens only with `STATS_ACCOUNT_ID` set, not for any `CLOUDFLARE_TOKEN`.

The admin's links to old tokens go to the account's tokens page (`/?to=/:account/api-tokens`): the tokens `blog` minted are account tokens, which `/profile/api-tokens` does not list. A Replace action shows the paste field again while the stored token stays until the new one is saved.

Follows in later PRs: the CLI (`blog setup`, `blog deploy` store this token instead of minting) and the admin screen. Until the CLI change, `blog deploy` still mints `UPDATE_TOKEN`; the next save revokes it again.
