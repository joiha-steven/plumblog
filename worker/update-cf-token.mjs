
import { STATS_SECRET, TOKEN_SECRET, UPDATE_SECRET } from "./cf-secrets.mjs";

export { STATS_SECRET, TOKEN_SECRET, UPDATE_SECRET };
export const TOKEN_SECRETS = [TOKEN_SECRET, UPDATE_SECRET, STATS_SECRET];
export const FORGOTTEN_SECRETS = [TOKEN_SECRET, UPDATE_SECRET];
const DETAIL_MAX = 300;

const kept = (env, name) => String(env?.[name] ?? "").trim();

export const pasted = (fields) => (typeof fields?.token === "string" ? fields.token.trim() : "");

export const remembered = (env) => kept(env, TOKEN_SECRET) || kept(env, UPDATE_SECRET);

export const oldUpdater = (env) => kept(env, UPDATE_SECRET);

export const oldStats = (env) => kept(env, STATS_SECRET);

export const oneToken = (env) => kept(env, TOKEN_SECRET);

export const authorization = (token) => ({ authorization: `Bearer ${token}` });

export async function activeId(call, base, account, accountOnly = false) {
  return (await activeAt(call, base, account, accountOnly))?.id ?? null;
}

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

export async function revoke(call, base, account, id) {
  try {
    await call("DELETE", `${base}/accounts/${account}/tokens/${encodeURIComponent(id)}`);
  } catch (e) {
    if (e.status !== 404) throw e;
  }
}

export async function tokenName(call, base, account, id) {
  try {
    const r = await call("GET", `${base}/accounts/${account}/tokens/${encodeURIComponent(id)}`);
    return typeof r?.name === "string" ? r.name : "";
  } catch (e) {
    if (e.status === 404) return null;
    throw e;
  }
}

export const tokenObject = (call, base, owner, id) => call("GET", `${base}/${owner}/tokens/${encodeURIComponent(id)}`);

export const mintedUpdaterName = (script) => `plumblog ${script} updater`;

export const mintedStatsName = (script) => `plumblog ${script} stats`;

export const tokenShaped = (t) => t.length >= 20 && t.length <= 512 && /^[\x21-\x7e]+$/.test(t);

export const redact = (text, ...tokens) => tokens.reduce((out, t) => (t ? out.split(t).join("[token]") : out), String(text));

export const scrub = (text, ...tokens) => [...redact(text, ...tokens)].slice(0, DETAIL_MAX).join("");

export const tokenMark = async (token) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token)))].slice(0, 6).map((b) => b.toString(16).padStart(2, "0")).join("");
