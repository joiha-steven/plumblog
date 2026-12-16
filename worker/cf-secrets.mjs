
export const TOKEN_SECRET = "CLOUDFLARE_TOKEN";
export const UPDATE_SECRET = "UPDATE_TOKEN";
export const STATS_SECRET = "STATS_READ_TOKEN";

export const hasStatsToken = (env) => Boolean(env.STATS_ACCOUNT_ID && (env[TOKEN_SECRET] || env[STATS_SECRET]));

export const hasOldToken = (env) => Boolean(env[TOKEN_SECRET] && (env[UPDATE_SECRET] || env[STATS_SECRET]));
