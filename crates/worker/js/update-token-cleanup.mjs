// After the one token is stored (update-token.mjs, issue #908): revoke the narrow tokens
// `blog` minted before it, by id and never by name, then delete their secrets. The stats token's
// id is in the setting `stats_token_id` (crates/cli/src/narrow_secrets.rs); the updater's is
// asked of Cloudflare with that token itself, and it is revoked only if its name is the one
// `blog` gave it for this Worker: an UPDATE_TOKEN the owner pasted before #908 may be their own,
// even shared with another blog, so only its secret goes and the answer
// gives that name. The one just stored is never revoked. A revoke or verify that fails for any reason but "already gone" keeps that old
// secret and id, so the next save tries again; the answer names it and the log says why.

import { activeId, mintedUpdaterName, oldUpdater, revoke, scrub, STATS_SECRET, tokenName, UPDATE_SECRET } from "./update-cf-token.mjs";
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
 * Cleans up once `given` (id `ownId`) is stored; `cf` calls with it, `names` are the secrets
 * Cloudflare listed before. Returns `kept`, the old tokens to retry ("updater", "stats"), and
 * `left`, the name of an updater token left alone (never a token value), else null.
 */
export async function cleanUp(c, s, cf, given, ownId, names) {
  const base = c.bases.cloudflare;
  const old = oldUpdater(c.env);
  const kept = [];
  let left = null;
  let foreign = null;
  const keep = (which, e) => {
    kept.push(which);
    console.error(`${c.log} update: old ${which} token not revoked, kept for the next save: ${scrub(e?.message ?? e, given, old)}`);
  };
  // No UPDATE_TOKEN secret: nothing to revoke, nothing said.
  if (old) {
    try {
      if (old !== given) {
        const id = await activeId(api(base, s, old).call, base, s.account, true);
        // null (the id or the name): gone already. Another name: the owner's own token, left alone.
        const name = id && id !== ownId ? await tokenName(cf.call, base, s.account, id) : null;
        if (name === mintedUpdaterName(s.script)) await revoke(cf.call, base, s.account, id);
        else if (name !== null) foreign = scrub(name, given, old);
      }
      await cf.deleteSecret(UPDATE_SECRET);
      // Only once its secret is gone: until then the next save looks again.
      left = foreign;
    } catch (e) {
      keep("updater", e);
    }
  }
  try {
    const id = await statsId(c.env.DB);
    if (id && id !== ownId) await revoke(cf.call, base, s.account, id);
    if (names.includes(STATS_SECRET)) await cf.deleteSecret(STATS_SECRET);
    if (id) await c.env.DB.prepare("DELETE FROM settings WHERE key = ?1").bind(MARKER).run();
  } catch (e) {
    keep("stats", e);
  }
  return { kept, left };
}
