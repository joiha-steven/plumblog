// The names of the secrets that hold a Cloudflare token, and the one check entry.mjs needs when
// an isolate starts. Apart from update-cf-token.mjs, which handles the tokens themselves, so that
// every isolate parses only this (counted in entry.mjs's size cap, scripts/check).

/** The owner's one Cloudflare token (crates/model CLOUDFLARE_TOKEN, issue #908). */
export const TOKEN_SECRET = "CLOUDFLARE_TOKEN";
/** The updater's narrow token from before #908: read only when the one is absent. */
export const UPDATE_SECRET = "UPDATE_TOKEN";
/** The stats read token from before #908 (crates/model STATS_READ_TOKEN): the same fallback. */
export const STATS_SECRET = "STATS_READ_TOKEN";

/**
 * Whether stats is connected and has a token to read with (entry.mjs's cron gate). The account
 * id is what `blog stats connect` (or a token save) writes; a CLOUDFLARE_TOKEN alone is the
 * updater's and opens nothing.
 */
export const hasStatsToken = (env) => Boolean(env.STATS_ACCOUNT_ID && (env[TOKEN_SECRET] || env[STATS_SECRET]));

/** Whether an old minted token waits for the cron to retire it (update-old-token.mjs): the one is stored next to it. */
export const hasOldToken = (env) => Boolean(env[TOKEN_SECRET] && (env[UPDATE_SECRET] || env[STATS_SECRET]));
