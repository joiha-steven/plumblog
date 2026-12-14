// The cron's cleanup of the narrow tokens `blog` minted before #908 (decision
// 2026-12-14-one-token-stored): once CLOUDFLARE_TOKEN is stored next to an old UPDATE_TOKEN or
// STATS_READ_TOKEN (the CLI stores the one but cannot read the old ones back), each old token is
// retired as the save does (update-token-cleanup.mjs `retire`): it verifies itself for its id, the
// one token revokes that id only under the name `blog` gave it, then its secret goes. The stats
// token goes only once the one token is seen reading Analytics, with STATS_ACCOUNT_ID stored
// first, so statistics read throughout. One try per cron run, with short calls; a failure waits
// for the next run. Every secret change redeploys the Worker, so the try goes through the token
// save's own guards (update-token.mjs `guarded`, `unserved`): blocked by a run, its lease or a
// version not serving alone, it writes and revokes nothing and says nothing. An outcome is
// reported only when it differs from the last one reported for that token (kept in R2), so a
// failure repeating every run is logged once, and only while the wasm has a call left to log it.

import { activeId, oneToken } from "./update-cf-token.mjs";
import { api, CfError, site } from "./update-cloudflare.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";
import { guarded, unserved } from "./update-token.mjs";
import { oldHeld, retireOld } from "./update-token-cleanup.mjs";

export const OLD_TOKEN_KEY = `${STATE_PREFIX}old-token.json`;
// Each call's cut: the cron has other work, and the next run tries again.
export const OLD_TOKEN_TIMEOUT_MS = 5_000;
const STATS_ACCOUNT = "STATS_ACCOUNT_ID";
const SUCCESS = ["revoked", "left", "dropped"];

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

/** One try for each old token held: `[["updater" | "stats", result]]`, or `refuse`'s answer when the newest upload is not serving alone. */
async function attempt(c, token, refuse) {
  const env = c.env;
  const olds = oldHeld(env);
  const which = olds.map(([w]) => w);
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
  try {
    const no = await unserved(cf, refuse);
    if (no) return no;
  } catch (e) {
    return which.map((w) => [w, failed(e)]);
  }
  const out = [];
  for (const old of olds) {
    const w = old[0];
    try {
      if (w === "stats") {
        const blocked = await analyticsBlocks(cf, base, s);
        if (blocked) {
          out.push([w, blocked]);
          continue;
        }
        if (!String(env[STATS_ACCOUNT] ?? "").trim()) await cf.putSecret(STATS_ACCOUNT, s.account);
      }
      const r = await retireOld(c, s, cf, token, ownId, old, OLD_TOKEN_TIMEOUT_MS);
      out.push([w, { outcome: r.outcome }]);
    } catch (e) {
      out.push([w, failed(e)]);
    }
  }
  return out;
}

// The last R2 failure said in this isolate: said once, not every tick.
let r2Said = "";
function r2Failed(c, what) {
  if (what !== r2Said) console.error(`${c.log} update: old token: ${what}`);
  r2Said = what;
}

/** The outcome last reported for each token (`{ updater?, stats? }`); null when unreadable (said once). */
async function lastReported(c) {
  try {
    const o = await c.env.MEDIA.get(OLD_TOKEN_KEY);
    const last = o ? await o.json() : null;
    return last && typeof last === "object" ? last : {};
  } catch (e) {
    r2Failed(c, `last outcome unreadable: ${e}`);
    return null;
  }
}

/**
 * Which of `tried` the wasm logs (`report`), at most `fields.calls_left` (the calls it has left
 * for a row), and the mark of each kept in R2 first. A failure is said only once its mark is
 * kept, else an R2 that cannot be written would make it a row every tick; a success is said even
 * unmarked, since its secret is gone and it does not come back each tick.
 */
async function reported(c, tried) {
  const last = await lastReported(c);
  const next = { ...last };
  let room = Number.isInteger(c.fields.calls_left) ? c.fields.calls_left : 0;
  const results = tried.map(([w, r]) => {
    const said = r.outcome === "failed" ? `failed ${r.error} ${r.reason}` : r.outcome;
    const prev = last?.[w];
    const repeat = said === prev || (said === "dropped" && SUCCESS.includes(prev));
    const report = !repeat && room > 0 && (last !== null || r.outcome !== "failed");
    if (report) {
      room -= 1;
      next[w] = said;
    }
    return { token: w, ...r, report };
  });
  if (results.some((r) => r.report)) {
    try {
      await c.env.MEDIA.put(OLD_TOKEN_KEY, JSON.stringify(next));
      r2Said = "";
    } catch (e) {
      r2Failed(c, `outcome not kept: ${e}`);
      for (const r of results) if (r.outcome === "failed") r.report = false;
    }
  }
  for (const r of results) if (r.report && r.outcome === "failed") console.error(`${c.log} update: old ${r.token} token kept for the next run: ${r.reason}`);
  return results;
}

/**
 * `{ body: { results: [{ token, outcome, error?, reason?, report }] } }`, one per old token held
 * ([] when the one token or both old ones are absent: no call made; [] too when blocked: see the
 * header). `token`: "updater" or "stats". `outcome`: "revoked", "left" (another name: only the
 * secret went), "dropped" (gone already: only the secret went) or "failed". `report`: whether the
 * wasm writes its system log line (`reported`). A "dropped" right after a success is the same
 * cleanup seen by a run of the version from before the secret went: not said again.
 */
export async function oldToken(c) {
  const token = oneToken(c.env);
  if (!token || !oldHeld(c.env).length) return { body: { results: [] } };
  const refuse = (code) => ({ blocked: code });
  const tried = await guarded(c, refuse, () => attempt(c, token, refuse));
  if (!Array.isArray(tried)) return { body: { results: [] } };
  return { body: { results: await reported(c, tried) } };
}
