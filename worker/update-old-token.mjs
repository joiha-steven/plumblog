
import { activeId, oneToken, tokenMark } from "./update-cf-token.mjs";
import { api, CfError, site } from "./update-cloudflare.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";
import { guarded, unserved } from "./update-token.mjs";
import { oldHeld, retireOld } from "./update-token-cleanup.mjs";

export const OLD_TOKEN_KEY = `${STATE_PREFIX}old-token.json`;
export const OLD_TOKEN_TIMEOUT_MS = 5_000;
const STATS_ACCOUNT = "STATS_ACCOUNT_ID";
const SUCCESS = ["revoked", "left", "dropped"];
const FIRST_WAIT_MS = 20 * 60_000;
const MAX_WAIT_MS = 24 * 3_600_000;

function failed(e, error = null) {
  if (!(e instanceof CfError)) return { outcome: "failed", error: error ?? "cloudflare_error", reason: "unexpected", lasting: false };
  const codes = e.cfCodes.length ? ` (${e.cfCodes.join(",")})` : "";
  const known = ["token_rejected", "account_mismatch", "rollback_first"].includes(e.code);
  const lasting = e.status === 401 || e.status === 403 || ["token_rejected", "account_mismatch"].includes(e.code);
  return { outcome: "failed", error: error ?? (known ? e.code : "cloudflare_error"), reason: `${e.code}${e.status ? ` HTTP ${e.status}` : ""}${codes}`, lasting };
}

async function analyticsBlocks(cf, base, s) {
  try {
    await cf.call("POST", `${base}/accounts/${s.account}/analytics_engine/sql`, "SHOW TABLES");
    return null;
  } catch (e) {
    const refused = e instanceof CfError && (e.status === 401 || e.status === 403);
    return failed(e, refused ? "token_needs_analytics" : null);
  }
}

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
  if (!ownId) return which.map((w) => [w, { outcome: "failed", error: "token_rejected", reason: "the stored token is not active", lasting: true }]);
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

let r2Said = "";
function r2Failed(c, what) {
  if (what !== r2Said) console.error(`${c.log} update: old token: ${what}`);
  r2Said = what;
}

async function lastState(c) {
  try {
    const o = await c.env.MEDIA.get(OLD_TOKEN_KEY);
    const last = o ? await o.json() : null;
    return { said: last && typeof last === "object" ? last : {}, wait: o?.customMetadata ?? {} };
  } catch (e) {
    r2Failed(c, `last outcome unreadable: ${e}`);
    return null;
  }
}

function backOff(tried, prev, mark, now) {
  const fails = tried.filter(([, r]) => r.outcome === "failed");
  if (!fails.length || !fails.every(([, r]) => r.lasting)) return {};
  const wait = Math.min(MAX_WAIT_MS, prev.of === mark && Number(prev.wait) > 0 ? 2 * Number(prev.wait) : FIRST_WAIT_MS);
  return { next: String(now + wait), wait: String(wait), of: mark };
}

async function reported(c, tried, state, mark) {
  const last = state?.said ?? null;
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
    const shown = { token: w, ...r, report };
    delete shown.lasting;
    return shown;
  });
  const wait = state ? backOff(tried, state.wait, mark, Date.now()) : {};
  const waitChanged = state && (wait.next ?? "") !== (state.wait.next ?? "");
  if (results.some((r) => r.report) || waitChanged) {
    try {
      await c.env.MEDIA.put(OLD_TOKEN_KEY, JSON.stringify(next), { customMetadata: wait });
      r2Said = "";
    } catch (e) {
      r2Failed(c, `outcome not kept: ${e}`);
      for (const r of results) if (r.outcome === "failed") r.report = false;
    }
  }
  for (const r of results) if (r.report && r.outcome === "failed") console.error(`${c.log} update: old ${r.token} token kept for the next run: ${r.reason}`);
  return results;
}

export async function oldToken(c) {
  const token = oneToken(c.env);
  if (!token || !oldHeld(c.env).length) return { body: { results: [] } };
  const state = await lastState(c);
  const mark = `${await tokenMark(token)}:${c.running?.version_id ?? "-"}`;
  if (state && Number(state.wait.next) > Date.now() && state.wait.of === mark) return { body: { results: [] } };
  const refuse = (code) => ({ blocked: code });
  const tried = await guarded(c, refuse, () => attempt(c, token, refuse));
  if (!Array.isArray(tried)) return { body: { results: [] } };
  return { body: { results: await reported(c, tried, state, mark) } };
}
