// After the one token is stored (update-token.mjs, issue #908): revoke the narrow tokens
// `blog` minted before it, by id and never by name, then delete their secrets. The stats token's
// id is in the setting `stats_token_id` (crates/cli/src/one_token.rs); the updater's is
// asked of Cloudflare with that token itself, and it is revoked only if its name is the one
// `blog` gave it for this Worker: an UPDATE_TOKEN the owner pasted before #908 may be their own,
// even shared with another blog, so only its secret goes and the answer
// gives that name. The stats token is revoked only under the name `blog` gave it too: a settings
// row restored from another blog's backup carries that blog's id. The one just stored is never revoked. A revoke or verify that fails for any reason but "already gone" keeps that old
// secret and id, so the next save tries again; the answer names it and the log says why.

import { activeId, mintedStatsName, mintedUpdaterName, oldStats, oldUpdater, revoke, scrub, STATS_SECRET, tokenName, UPDATE_SECRET } from "./update-cf-token.mjs";
import { api } from "./update-cloudflare.mjs";

const MARKER = "stats_token_id";

/** The stats token id `blog` stored, else null. */
async function statsId(db) {
  const row = await db.prepare("SELECT value_json FROM settings WHERE key = ?1").bind(MARKER).first();
  if (!row) return null;
  const id = JSON.parse(row.value_json);
  return typeof id === "string" && id ? id : null;
}

/**
 * Retires the old token `old` held in secret `secret` once `given` (id `ownId`) is stored; `cf`
 * calls with `given`. `old` verifies itself under the account for its id; `given` reads that one
 * id and revokes it only under the name `minted`; then the secret goes. Returns `{ outcome, left }`:
 * "revoked", "left" (another name: the owner's own token, left alone and named in `left`) or
 * "dropped" (invalid, revoked or the same token: only the secret went). Throws on any other
 * failure, the secret kept. `timeoutMs` cuts `old`'s own call.
 */
export async function retire(c, s, cf, given, ownId, { secret, old, minted, timeoutMs }) {
  const base = c.bases.cloudflare;
  let outcome = "dropped";
  let left = null;
  if (old !== given) {
    const id = await activeId(api(base, s, old, timeoutMs).call, base, s.account, true);
    // null (the id or the name): gone already.
    const name = id && id !== ownId ? await tokenName(cf.call, base, s.account, id) : null;
    if (name === minted) await revoke(cf.call, base, s.account, id);
    else if (name !== null) left = scrub(name, given, old);
    outcome = name === null ? "dropped" : left === null ? "revoked" : "left";
  }
  await cf.deleteSecret(secret);
  // Only once its secret is gone: until then the next try looks again.
  return { outcome, left };
}

/** The old tokens held for the cron's cleanup (update-old-token.mjs): `[["updater" | "stats", token]]`. */
export const oldHeld = (env) => [["updater", oldUpdater(env)], ["stats", oldStats(env)]].filter(([, t]) => t);

/** `retire` for the cron: old token `which` ("updater" | "stats", from `oldHeld`), its secret and minted name. */
export function retireOld(c, s, cf, given, ownId, [which, old], timeoutMs) {
  const stats = which === "stats";
  const minted = (stats ? mintedStatsName : mintedUpdaterName)(s.script);
  return retire(c, s, cf, given, ownId, { secret: stats ? STATS_SECRET : UPDATE_SECRET, old, minted, timeoutMs });
}

/**
 * Cleans up once `given` (id `ownId`) is stored; `cf` calls with it, `names` are the secrets
 * Cloudflare listed before. Returns `kept`, the old tokens to retry ("updater", "stats"), and
 * `left`, the name of an old token left alone (never a token value; the updater's first), else
 * null. `stats: false` (a forget) leaves the stats token, its secret and id as they are: on a blog
 * from before #908 it is what still reads the statistics.
 */
export async function cleanUp(c, s, cf, given, ownId, names, { stats = true } = {}) {
  const base = c.bases.cloudflare;
  const old = oldUpdater(c.env);
  const kept = [];
  let left = null;
  const keep = (which, e) => {
    kept.push(which);
    console.error(`${c.log} update: old ${which} token not revoked, kept for the next save: ${scrub(e?.message ?? e, given, old)}`);
  };
  // No UPDATE_TOKEN secret: nothing to revoke, nothing said.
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
    // Another name: not the one `blog` minted for this Worker, so never revoked; said once its secret is gone.
    if (name !== null && name !== mintedStatsName(s.script)) left ??= scrub(name, given, old);
  } catch (e) {
    keep("stats", e);
  }
  return { kept, left };
}
