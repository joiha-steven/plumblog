// The names of the secrets that hold a Cloudflare token, and the one check entry.mjs needs when
// an isolate starts. Apart from update-cf-token.mjs, which handles the tokens themselves, so that
// every isolate parses only this (counted in entry.mjs's size cap, scripts/check).

/** The Worker secret a remembered token is kept in. */
export const TOKEN_SECRET = "UPDATE_TOKEN";
/** The stats read token's secret (crates/model STATS_READ_TOKEN). */
export const STATS_SECRET = "STATS_READ_TOKEN";

/** Whether the stats read token is set (entry.mjs's cron gate). */
export const hasStatsToken = (env) => Boolean(env[STATS_SECRET]);
