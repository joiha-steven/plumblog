
import { activeId, mintedStatsName, mintedUpdaterName, oldStats, oldUpdater, revoke, scrub, STATS_SECRET, tokenName, UPDATE_SECRET } from "./update-cf-token.mjs";
import { api } from "./update-cloudflare.mjs";

const MARKER = "stats_token_id";

async function statsId(db) {
  const row = await db.prepare("SELECT value_json FROM settings WHERE key = ?1").bind(MARKER).first();
  if (!row) return null;
  const id = JSON.parse(row.value_json);
  return typeof id === "string" && id ? id : null;
}

export async function retire(c, s, cf, given, ownId, { secret, old, minted, timeoutMs }) {
  const base = c.bases.cloudflare;
  let outcome = "dropped";
  let left = null;
  if (old !== given) {
    const id = await activeId(api(base, s, old, timeoutMs).call, base, s.account, true);
    const name = id && id !== ownId ? await tokenName(cf.call, base, s.account, id) : null;
    if (name === minted) await revoke(cf.call, base, s.account, id);
    else if (name !== null) left = scrub(name, given, old);
    outcome = name === null ? "dropped" : left === null ? "revoked" : "left";
  }
  await cf.deleteSecret(secret);
  return { outcome, left };
}

export const oldHeld = (env) => [["updater", oldUpdater(env)], ["stats", oldStats(env)]].filter(([, t]) => t);

export function retireOld(c, s, cf, given, ownId, [which, old], timeoutMs) {
  const stats = which === "stats";
  const minted = (stats ? mintedStatsName : mintedUpdaterName)(s.script);
  return retire(c, s, cf, given, ownId, { secret: stats ? STATS_SECRET : UPDATE_SECRET, old, minted, timeoutMs });
}

export async function cleanUp(c, s, cf, given, ownId, names, { stats = true } = {}) {
  const base = c.bases.cloudflare;
  const old = oldUpdater(c.env);
  const kept = [];
  let left = null;
  const keep = (which, e) => {
    kept.push(which);
    console.error(`${c.log} update: old ${which} token not revoked, kept for the next save: ${scrub(e?.message ?? e, given, old)}`);
  };
  if (old) {
    try {
      left = (await retire(c, s, cf, given, ownId, { secret: UPDATE_SECRET, old, minted: mintedUpdaterName(s.script) })).left;
    } catch (e) {
      keep("updater", e);
    }
  }
  if (!stats) return { kept, left };
  try {
    const id = await statsId(c.env.DB);
    const name = id && id !== ownId ? await tokenName(cf.call, base, s.account, id) : null;
    if (name === mintedStatsName(s.script)) await revoke(cf.call, base, s.account, id);
    if (names.includes(STATS_SECRET)) await cf.deleteSecret(STATS_SECRET);
    if (id) await c.env.DB.prepare("DELETE FROM settings WHERE key = ?1").bind(MARKER).run();
    if (name !== null && name !== mintedStatsName(s.script)) left ??= scrub(name, given, old);
  } catch (e) {
    keep("stats", e);
  }
  return { kept, left };
}
