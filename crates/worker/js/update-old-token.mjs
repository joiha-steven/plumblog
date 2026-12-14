// The cron's cleanup of the narrow tokens `blog` minted before #908 (decision
// 2026-12-14-one-token-stored): once CLOUDFLARE_TOKEN is stored next to an old UPDATE_TOKEN or
// STATS_READ_TOKEN (the CLI stores the one but cannot read the old ones back), each old token is
// retired as the save does (update-token-cleanup.mjs `retire`): it verifies itself for its id, the
// one token revokes that id only under the name `blog` gave it, then its secret goes. The stats
// token goes only once the one token is seen reading Analytics, with STATS_ACCOUNT_ID stored
// first, so statistics read throughout. One try per cron run, with short calls; a failure waits
// for the next run. An outcome is reported only when it differs from the last one reported for
// that token (kept in R2), so a failure repeating every run is logged once.

import { activeId, mintedStatsName, mintedUpdaterName, oldUpdater, STATS_SECRET, TOKEN_SECRET, UPDATE_SECRET } from "./update-cf-token.mjs";
import { api, CfError, site } from "./update-cloudflare.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";
import { retire } from "./update-token-cleanup.mjs";

export const OLD_TOKEN_KEY = `${STATE_PREFIX}old-token.json`;
// Each call's cut: the cron has other work, and the next run tries again.
export const OLD_TOKEN_TIMEOUT_MS = 5_000;
const STATS_ACCOUNT = "STATS_ACCOUNT_ID";
const SUCCESS = ["revoked", "left", "dropped"];

const held = (env, name) => String(env[name] ?? "").trim();

/** A failure as `{ outcome, error, reason }`: an `update.*` code (crates/model) and a short reason with no token in it. */
function failed(e, error = null) {
  if (!(e instanceof CfError)) return { outcome: "failed", error: error ?? "cloudflare_error", reason: "unexpected" };
  const codes = e.cfCodes.length ? ` (${e.cfCodes.join(",")})` : "";
  const known = ["token_rejected", "account_mismatch", "rollback_first"].includes(e.code);
  return { outcome: "failed", error: error ?? (known ? e.code : "cloudflare_error"), reason: `${e.code}${e.status ? ` HTTP ${e.status}` : ""}${codes}` };
}

/** Whether the one token reads Analytics: null when it does, else the failure that keeps the stats token. */
async function analyticsBlocks(cf, base, s) {
  try {
    await cf.call("POST", `${base}/accounts/${s.account}/analytics_engine/sql`, "SHOW TABLES");
    return null;
  } catch (e) {
    const refused = e instanceof CfError && (e.status === 401 || e.status === 403);
    return failed(e, refused ? "token_needs_analytics" : null);
  }
}

/** One try for each old token held: `[["updater" | "stats", result]]`. */
async function attempt(c, token) {
  const env = c.env;
  const which = [held(env, UPDATE_SECRET) && "updater", held(env, STATS_SECRET) && "stats"].filter(Boolean);
  const s = site(env);
  if (!s) return which.map((w) => [w, { outcome: "failed", error: "needs_deploy", reason: "no CF_ACCOUNT_ID/CF_SCRIPT_NAME" }]);
  const base = c.bases.cloudflare;
  const cf = api(base, s, token, OLD_TOKEN_TIMEOUT_MS);
  let ownId;
  try {
    ownId = await activeId(cf.call, base, s.account);
  } catch (e) {
    return which.map((w) => [w, failed(e)]);
  }
  if (!ownId) return which.map((w) => [w, { outcome: "failed", error: "token_rejected", reason: "the stored token is not active" }]);
  const out = [];
  for (const w of which) {
    const stats = w === "stats";
    try {
      if (stats) {
        const blocked = await analyticsBlocks(cf, base, s);
        if (blocked) {
          out.push([w, blocked]);
          continue;
        }
        if (!held(env, STATS_ACCOUNT)) await cf.putSecret(STATS_ACCOUNT, s.account);
      }
      const r = await retire(c, s, cf, token, ownId, {
        secret: stats ? STATS_SECRET : UPDATE_SECRET,
        old: stats ? held(env, STATS_SECRET) : oldUpdater(env),
        minted: (stats ? mintedStatsName : mintedUpdaterName)(s.script),
        timeoutMs: OLD_TOKEN_TIMEOUT_MS,
      });
      out.push([w, { outcome: r.outcome }]);
    } catch (e) {
      out.push([w, failed(e)]);
    }
  }
  return out;
}

/** The outcome last reported for each token (`{ updater?, stats? }`); {} when none or unreadable (then it is reported again). */
async function lastReported(c) {
  try {
    const o = await c.env.MEDIA.get(OLD_TOKEN_KEY);
    const last = o ? await o.json() : null;
    return last && typeof last === "object" ? last : {};
  } catch (e) {
    console.error(`${c.log} update: old token: last outcome unreadable: ${e}`);
    return {};
  }
}

/**
 * `{ body: { results: [{ token, outcome, error?, reason?, report }] } }`, one per old token held
 * ([] when the one token or both old ones are absent: no call made). `token`: "updater" or
 * "stats". `outcome`: "revoked", "left" (another name: only the secret went), "dropped" (gone
 * already: only the secret went) or "failed". `report`: whether the wasm writes its system log
 * line, false when the last one for that token said the same. A "dropped" right after a success
 * is the same cleanup seen by a run of the version from before the secret went: not said again.
 */
export async function oldToken(c) {
  const token = held(c.env, TOKEN_SECRET);
  if (!token || !(held(c.env, UPDATE_SECRET) || held(c.env, STATS_SECRET))) return { body: { results: [] } };
  const tried = await attempt(c, token);
  const last = await lastReported(c);
  const next = { ...last };
  const results = tried.map(([w, r]) => {
    const said = r.outcome === "failed" ? `failed ${r.error} ${r.reason}` : r.outcome;
    if (r.outcome === "failed") console.error(`${c.log} update: old ${w} token kept for the next run: ${r.reason}`);
    const repeat = said === last[w] || (said === "dropped" && SUCCESS.includes(last[w]));
    if (!repeat) next[w] = said;
    return { token: w, ...r, report: !repeat };
  });
  if (results.some((r) => r.report)) {
    try {
      await c.env.MEDIA.put(OLD_TOKEN_KEY, JSON.stringify(next));
    } catch (e) {
      console.error(`${c.log} update: old token: outcome not kept: ${e}`);
    }
  }
  return { body: { results } };
}
