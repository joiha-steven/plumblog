// The one place the Worker's JS handles a Cloudflare token (decisions 2026-12-07-update-js,
// 2026-12-14-one-token): which secret holds one, which token a request means, its shape, the
// header it travels in, whether it could make more tokens, and taking it out of any text before
// that text reaches an answer, a log line or R2. The wasm's twin is crates/worker/src/cf_token.rs. Named update-* so
// that it ships and is counted with the updater (scripts/worker-entry).

/** The Worker secret a remembered token is kept in. */
export const TOKEN_SECRET = "UPDATE_TOKEN";
/** The stats read token's secret (crates/model STATS_READ_TOKEN). */
export const STATS_SECRET = "STATS_READ_TOKEN";
// Error text kept for the log.
const DETAIL_MAX = 300;

/** The token the owner pasted into this request, else "". */
export const pasted = (fields) => (typeof fields?.token === "string" ? fields.token.trim() : "");

/** The token this Worker keeps, else "". */
export const remembered = (env) => String(env[TOKEN_SECRET] ?? "").trim();

/** Whether the stats read token is set (entry.mjs's cron gate). */
export const hasStatsToken = (env) => Boolean(env[STATS_SECRET]);

/** The header a Cloudflare token (or an upload's JWT) is sent in. */
export const authorization = (token) => ({ authorization: `Bearer ${token}` });

/**
 * Whether the token behind `call` may read, so also might create, API tokens of `account` or of
 * its user: such a token is never stored (decision 2026-12-14-one-token). Cloudflare answers
 * 401 or 403, or its code 1000 or 9109 (an account token asking about the user), when it may
 * not; anything else it says throws, so "cannot tell" refuses.
 */
export async function managesTokens(call, base, account) {
  for (const owner of [`accounts/${account}`, "user"]) {
    try {
      await call("GET", `${base}/${owner}/tokens/permission_groups`);
      return true;
    } catch (e) {
      if (e.status !== 401 && e.status !== 403 && !e.cfCodes.some((c) => c === 1000 || c === 9109)) throw e;
    }
  }
  return false;
}

/** A pasted token: printable ASCII without spaces, of a sane length (anything else could break the header). */
export const tokenShaped = (t) => t.length >= 20 && t.length <= 512 && /^[\x21-\x7e]+$/.test(t);

/** `text` without any of `tokens` in it, whole. */
export const redact = (text, ...tokens) => tokens.reduce((out, t) => (t ? out.split(t).join("[token]") : out), String(text));

/** `redact`, then cut to DETAIL_MAX (never cut first: that could leave half a token). */
export const scrub = (text, ...tokens) => [...redact(text, ...tokens)].slice(0, DETAIL_MAX).join("");
