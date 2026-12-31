// POST /api/v1/update/token/view (issue #908): the stored token as the owner may see it, after
// the wasm checked a fresh proof (password or passkey). Masked to its first and last 4
// characters and its length, never more. Per group the wasm hands over (`needed`: crates/model
// ONE_TOKEN_GROUPS, each with its probe and when the blog uses it), one cheap read with the
// token: 2xx present, 401/403 missing, anything else unknown. Most tokens may not read their own
// policies (403 9109 without API Tokens Read), so the full list, and the groups beyond the
// needed ones, only where Cloudflare answers it. Reads only: no lease, no write.

import { activeAt, remembered, tokenObject } from "./update-cf-token.mjs";
import { CfError, api, site } from "./update-cloudflare.mjs";
import { locatable, locate } from "./update-site.mjs";
import { statsUsed } from "./update-token.mjs";

// Characters shown at each end: with 20 the shortest token, 12 stay hidden.
const SHOWN = 4;
// Shorter than this (a token stored by hand, not Cloudflare's), only the length is shown: the
// ends of a short secret would give away too much of it.
const MASK_MIN = 20;
// A read is kept this long per isolate, so reopening the view asks Cloudflare nothing.
const CACHE_MS = 60_000;
const CACHE_MAX = 16;
// The Worker secret that says Turnstile is set up (crates/worker comments and sign-in gates).
const TURNSTILE_SECRET = "TURNSTILE_SECRET";
// key -> { at, read }: the key is a SHA-256 of the account and script (or the running version, where the
// deploy did not name them), API base and token, so a
// replaced token never meets the old one's result and the token itself is never kept as a key.
// Never answered or logged.
const cache = new Map();

/** The group names in a token's `policies` (Cloudflare's token object), each once. */
export function groupsOf(policies) {
  const names = new Set();
  for (const p of Array.isArray(policies) ? policies : []) {
    for (const g of Array.isArray(p?.permission_groups) ? p.permission_groups : []) if (typeof g?.name === "string") names.add(g.name);
  }
  return [...names];
}

/** The token's group names, or `{ unread }`: "inactive", "refused" (it may not read itself) or "unreachable". */
async function ownList(c, call, account) {
  const base = c.bases.cloudflare;
  try {
    const at = await activeAt(call, base, account);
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

/** Whether stats and Turnstile use the token, by the save's rule; secrets unreadable: Turnstile is probed. */
async function uses(c, cf) {
  let names = null;
  try {
    names = await cf.secretNames();
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    console.error(`${c.log} update: token view: secret names unread: ${e.code}: ${e.message}`);
  }
  return { stats: await statsUsed(c, names ?? []), turnstile: names ? names.includes(TURNSTILE_SECRET) : true };
}

/** One needed group's read: "present", "missing" or "unknown"; null when the blog does not use it. */
async function probe(c, cf, account, g, used) {
  if (g.used_when === "stats" && !(await used).stats) return null;
  if (g.used_when === "turnstile" && !(await used).turnstile) return null;
  try {
    await cf.call(g.probe_method === "POST" ? "POST" : "GET", `${account}${g.probe_path}`, typeof g.probe_body === "string" ? g.probe_body : undefined);
    return "present";
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    console.error(`${c.log} update: token view: probe ${g.group}: ${e.code}: ${e.message}`);
    return e.status === 401 || e.status === 403 ? "missing" : "unknown";
  }
}

/** `{ probes, list }`: every probe and the token's own list, at once. */
async function read(c, token, needed) {
  let s;
  try {
    s = await locate(c, token);
  } catch (e) {
    // A token Cloudflare refuses finds nothing: the owner still sees which one it is, and that it is inactive.
    if (e instanceof CfError && e.code === "token_rejected") return { probes: needed.map(() => "unknown"), list: { unread: "inactive" } };
    throw e;
  }
  const cf = api(c.bases.cloudflare, s, token);
  const account = `${c.bases.cloudflare}/accounts/${s.account}`;
  const used = uses(c, cf);
  const [list, ...probes] = await Promise.all([ownList(c, cf.call, s.account), ...needed.map((g) => probe(c, cf, account, g, used))]);
  return { probes, list };
}

async function keyOf(c, token) {
  const s = site(c.env) ?? { account: "version", script: c.running?.version_id };
  const bytes = new TextEncoder().encode([s.account, s.script, c.bases.cloudflare, token].join("\n"));
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** `read`, shared by the views of the same token within CACHE_MS. A read with an unknown answer is not kept. */
async function cached(c, token, needed) {
  const key = await keyOf(c, token);
  const now = Date.now();
  for (const [k, v] of cache) if (now - v.at >= CACHE_MS) cache.delete(k);
  const hit = cache.get(key);
  if (hit) return hit.read;
  const entry = { at: now, read: read(c, token, needed) };
  cache.set(key, entry);
  if (cache.size > CACHE_MAX) cache.delete(cache.keys().next().value);
  const drop = () => cache.get(key) === entry && cache.delete(key);
  try {
    const r = await entry.read;
    if (r.probes.includes("unknown") || r.list.unread === "unreachable") drop();
    return r;
  } catch (e) {
    drop();
    throw e;
  }
}

/** A needed group's light: the token's own list where read, else its probe. */
function light(g, state, has) {
  const present = state === null ? null : has ? has.includes(g.group) : state === "present" ? true : state === "missing" ? false : null;
  return { group: g.group, required: g.required === true, used: state !== null, probe: state, present };
}

/** `{ body }` (shape update_token_view), or `{ error, detail }`. */
export async function tokenView(c) {
  const token = remembered(c.env);
  const needed = (Array.isArray(c.needed) ? c.needed : []).filter((g) => typeof g?.group === "string" && typeof g?.probe_path === "string");
  if (!token) {
    return {
      body: {
        stored: false,
        token_start: null,
        token_end: null,
        token_length: null,
        permissions: null,
        permissions_unread: null,
        list_needs_tokens_read: false,
        lights_read_only: false,
        needed: needed.map((g) => ({ group: g.group, required: g.required === true, used: null, probe: null, present: null })),
        extra: [],
      },
    };
  }
  if (!locatable(c)) return { error: "update.needs_deploy", detail: "no CF_ACCOUNT_ID/CF_SCRIPT_NAME and no version id" };
  let seen;
  try {
    seen = await cached(c, token, needed);
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    return { error: `update.${e.code}`, detail: e.message };
  }
  const { probes: answered, list } = seen;
  // A token that is not active is refused everything: that says nothing about its permissions.
  const probes = list.unread === "inactive" ? answered.map((p) => p && "unknown") : answered;
  const has = list.groups ?? null;
  const known = new Set(needed.map((g) => g.group));
  const chars = [...token];
  const ends = chars.length >= MASK_MIN;
  return {
    body: {
      stored: true,
      token_start: ends ? chars.slice(0, SHOWN).join("") : null,
      token_end: ends ? chars.slice(-SHOWN).join("") : null,
      token_length: chars.length,
      permissions: has,
      permissions_unread: list.unread ?? null,
      list_needs_tokens_read: list.unread === "refused",
      lights_read_only: !has,
      needed: needed.map((g, i) => light(g, probes[i], has)),
      extra: has ? has.filter((g) => !known.has(g)) : [],
    },
  };
}
