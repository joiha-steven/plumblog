// The names of the secrets that hold a Cloudflare token, and the one check entry.mjs needs when
// an isolate starts. Apart from update-cf-token.mjs, which handles the tokens themselves, so that
// every isolate parses only this (counted in entry.mjs's size cap, scripts/check).

/** The owner's one Cloudflare token (crates/model CLOUDFLARE_TOKEN, issue #908). */
export const TOKEN_SECRET = "CLOUDFLARE_TOKEN";
/** The updater's narrow token from before #908: read only when the one is absent. */
export const UPDATE_SECRET = "UPDATE_TOKEN";
/** The stats read token from before #908 (crates/model STATS_READ_TOKEN): the same fallback. */
export const STATS_SECRET = "STATS_READ_TOKEN";

/** Whether stats has a token to read with (entry.mjs's cron gate). */
export const hasStatsToken = (env) => Boolean(env[TOKEN_SECRET] || env[STATS_SECRET]);
