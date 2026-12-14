// POST /api/v1/update/token/view (issue #908): the stored token as the owner may see it, after
// the wasm checked a fresh proof (password or passkey). Masked to its first and last 4
// characters and its length, never more; the permission groups Cloudflare lists for it, read
// with the token itself (verify for its id, then that one token's policies), never guessed from
// probes; and, per group the wasm hands over (`needed`: crates/model ONE_TOKEN_GROUPS), whether
// it is there. Reads only: no lease, no write.

import { activeAt, remembered, tokenObject } from "./update-cf-token.mjs";
import { CfError, api, site } from "./update-cloudflare.mjs";

// Characters shown at each end: with 20 the shortest token, 12 stay hidden.
const SHOWN = 4;

/** The group names in a token's `policies` (Cloudflare's token object), each once. */
export function groupsOf(policies) {
  const names = new Set();
  for (const p of Array.isArray(policies) ? policies : []) {
    for (const g of Array.isArray(p?.permission_groups) ? p.permission_groups : []) if (typeof g?.name === "string") names.add(g.name);
  }
  return [...names];
}

/** The token's group names, or `{ unread }`: "inactive", "refused" (it may not read itself) or "unreachable". */
async function permissions(c, s, token) {
  const base = c.bases.cloudflare;
  const { call } = api(base, s, token);
  try {
    const at = await activeAt(call, base, s.account);
    if (!at) return { unread: "inactive" };
    const t = await tokenObject(call, base, at.owner, at.id);
    return { groups: groupsOf(t?.policies) };
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    // The detail is scrubbed of the token by the call; logged for whoever debugs it.
    console.error(`${c.log} update: token view: permissions unread: ${e.code}: ${e.message}`);
    return { unread: e.status === 401 || e.status === 403 ? "refused" : "unreachable" };
  }
}

/** `{ body }` (shape update_token_view), or `{ error, detail }`. */
export async function tokenView(c) {
  const token = remembered(c.env);
  const needed = (Array.isArray(c.needed) ? c.needed : []).filter((g) => typeof g?.group === "string");
  if (!token) {
    return {
      body: { stored: false, token_start: null, token_end: null, token_length: null, permissions: null, permissions_unread: null, needed: needed.map((g) => ({ group: g.group, required: g.required === true, present: null })), extra: [] },
    };
  }
  const s = site(c.env);
  if (!s) return { error: "update.needs_deploy", detail: "no CF_ACCOUNT_ID/CF_SCRIPT_NAME" };
  const read = await permissions(c, s, token);
  const has = read.groups ?? null;
  const known = new Set(needed.map((g) => g.group));
  const chars = [...token];
  return {
    body: {
      stored: true,
      token_start: chars.slice(0, SHOWN).join(""),
      token_end: chars.slice(-SHOWN).join(""),
      token_length: chars.length,
      permissions: has,
      permissions_unread: read.unread ?? null,
      needed: needed.map((g) => ({ group: g.group, required: g.required === true, present: has ? has.includes(g.group) : null })),
      extra: has ? has.filter((g) => !known.has(g)) : [],
    },
  };
}
