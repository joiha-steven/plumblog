// The one place the Worker's JS handles a Cloudflare token (decisions 2026-12-07-update-js,
// 2026-12-14-one-token, issue #908): which secret holds one, which token a request means, its
// shape, the header it travels in, the token API (verify, revoke), and taking it out of any text
// before that text reaches an answer, a log line or R2. The wasm's twin is
// crates/worker/src/cf_token.rs. Named update-* so that it ships and is counted with the updater
// (scripts/worker-entry).

import { STATS_SECRET, TOKEN_SECRET, UPDATE_SECRET } from "./cf-secrets.mjs";

export { STATS_SECRET, TOKEN_SECRET, UPDATE_SECRET };
/** Every secret that may hold a Cloudflare token: the one, then the narrow ones `blog` minted before #908. */
export const TOKEN_SECRETS = [TOKEN_SECRET, UPDATE_SECRET, STATS_SECRET];
/** What forgetting deletes: the old stats read token stays (update-token.mjs `forget`). */
export const FORGOTTEN_SECRETS = [TOKEN_SECRET, UPDATE_SECRET];
// Error text kept for the log.
const DETAIL_MAX = 300;

const kept = (env, name) => String(env?.[name] ?? "").trim();

/** The token the owner pasted into this request, else "". */
export const pasted = (fields) => (typeof fields?.token === "string" ? fields.token.trim() : "");

/** The token this Worker keeps: the one, else (a blog from before #908) the updater's, else "". */
export const remembered = (env) => kept(env, TOKEN_SECRET) || kept(env, UPDATE_SECRET);

/** The old updater token, else "": only the cleanup uses it, to ask Cloudflare its own id. */
export const oldUpdater = (env) => kept(env, UPDATE_SECRET);

/** The old stats read token from before #908, else "": the cron's cleanup retires it. */
export const oldStats = (env) => kept(env, STATS_SECRET);

/** The one token alone (no fallback to the updater's), else "". */
export const oneToken = (env) => kept(env, TOKEN_SECRET);

/** The header a Cloudflare token (or an upload's JWT) is sent in. */
export const authorization = (token) => ({ authorization: `Bearer ${token}` });

/**
 * The id of the token behind `call` (update-cloudflare.mjs) while it is active, else null
 * (Cloudflare says invalid, revoked, expired or disabled). User tokens verify at /user, account
 * tokens under their account (as `blog` does); `accountOnly` skips the first, for the tokens
 * `blog` minted. Any other failure throws its CfError: "cannot tell" is never "gone".
 */
export async function activeId(call, base, account, accountOnly = false) {
  return (await activeAt(call, base, account, accountOnly))?.id ?? null;
}

/** `activeId`, with where the token lives: `{ id, owner }` (`owner`: "user" or "accounts/<id>"), else null. */
export async function activeAt(call, base, account, accountOnly = false) {
  const owners = accountOnly ? [`accounts/${account}`] : ["user", `accounts/${account}`];
  for (const owner of owners) {
    try {
      const r = await call("GET", `${base}/${owner}/tokens/verify`);
      return r?.status === "active" && typeof r?.id === "string" ? { id: r.id, owner } : null;
    } catch (e) {
      if (e.code !== "token_rejected") throw e;
    }
  }
  return null;
}

/** Revokes the account token `id` with the token behind `call`; one already gone (404) counts as revoked. */
export async function revoke(call, base, account, id) {
  try {
    await call("DELETE", `${base}/accounts/${account}/tokens/${encodeURIComponent(id)}`);
  } catch (e) {
    if (e.status !== 404) throw e;
  }
}

/** The name of the account token `id`, read with the token behind `call` (that one id, never a list); null when it is gone (404). */
export async function tokenName(call, base, account, id) {
  try {
    const r = await call("GET", `${base}/accounts/${account}/tokens/${encodeURIComponent(id)}`);
    return typeof r?.name === "string" ? r.name : "";
  } catch (e) {
    if (e.status === 404) return null;
    throw e;
  }
}

/** The token `id`'s own object (with its `policies`), read where it verified (`owner`, from `activeAt`) with the token behind `call`. */
export const tokenObject = (call, base, owner, id) => call("GET", `${base}/${owner}/tokens/${encodeURIComponent(id)}`);

/** The name `blog` gives the updater token it mints for Worker `script` (before #908). */
export const mintedUpdaterName = (script) => `plumblog ${script} updater`;

/** The same for the stats read token (`blog stats connect`). */
export const mintedStatsName = (script) => `plumblog ${script} stats`;

/** A pasted token: printable ASCII without spaces, of a sane length (anything else could break the header). */
export const tokenShaped = (t) => t.length >= 20 && t.length <= 512 && /^[\x21-\x7e]+$/.test(t);

/** `text` without any of `tokens` in it, whole. */
export const redact = (text, ...tokens) => tokens.reduce((out, t) => (t ? out.split(t).join("[token]") : out), String(text));

/** `redact`, then cut to DETAIL_MAX (never cut first: that could leave half a token). */
export const scrub = (text, ...tokens) => [...redact(text, ...tokens)].slice(0, DETAIL_MAX).join("");

/** A short SHA-256 mark of `token`, never the token itself: which token a back-off was set for (update-old-token.mjs). */
export const tokenMark = async (token) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token)))].slice(0, 6).map((b) => b.toString(16).padStart(2, "0")).join("");
