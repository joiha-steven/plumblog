# One Cloudflare token, stored by the blog

Status: Accepted

Supersedes `2026-12-14-one-token.md` (issue #908). The owner gives the blog one Cloudflare token, the one `blog setup` gets, and the Worker keeps exactly that token as the secret `CLOUDFLARE_TOKEN`. The updater, the plugin Worker deploy, the plan probe and stats all use it. The blog no longer mints narrow tokens and no longer refuses a token that can manage API tokens. The admin shows the stored token masked, with the permissions it was checked for, and lets the owner replace it.

Why: the owner asked for one token, given once and never asked for again (2026-12-14). Minting narrow tokens made two more secrets to keep in step and still needed the strong token on the owner's computer.

Saving (`PUT /api/v1/update/token`, `remember: true`), in order:

1. Check the token with reads only: it lists this Worker's secrets, it is active (`/user/tokens/verify`, else `/accounts/{id}/tokens/verify`), it lists the account's D1 databases, and, only while `STATS_READ_TOKEN` is stored, it runs `SHOW TABLES` on the Analytics Engine SQL API. A 401 or 403 stores nothing and says which permission is missing (`update.token_needs_d1`, `update.token_needs_analytics`).
2. Write `STATS_ACCOUNT_ID` if missing, then `CLOUDFLARE_TOKEN`. A failed write revokes nothing.
3. Clean up the old minted tokens, by id only, never by listing or searching:
   - Stats: the id in the D1 setting `stats_token_id`; revoke it with the new token, then delete `STATS_READ_TOKEN` and the setting.
   - Updater: only if `UPDATE_TOKEN` exists. That token verifies itself under the account to give its id; the new token reads that one id and revokes it only if its name is exactly `plumblog <worker> updater`, the name `blog` gave it. Any other name is a token the owner made: the secret is deleted, the token left alone. Invalid, revoked or expired: the secret is deleted.
   - An old id equal to the new token's own is never revoked. A 404 is "already gone". Any other failure keeps that secret and id for the next save, is named in `old_tokens_kept` and logged without the token.

Reading: `CLOUDFLARE_TOKEN` first; while it is absent, the old `UPDATE_TOKEN` and `STATS_READ_TOKEN`, so a blog from before keeps working. Forgetting deletes all three secrets and revokes nothing.

Follows in later PRs: the CLI (`blog setup`, `blog deploy` store this token instead of minting) and the admin screen. Until the CLI change, `blog deploy` still mints `UPDATE_TOKEN`; the next save revokes it again.
