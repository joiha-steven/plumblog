
import { activeAt, remembered, tokenObject } from "./update-cf-token.mjs";
import { CfError, api, site } from "./update-cloudflare.mjs";
import { statsUsed } from "./update-token.mjs";

const SHOWN = 4;
const MASK_MIN = 20;
const CACHE_MS = 60_000;
const CACHE_MAX = 16;
const TURNSTILE_SECRET = "TURNSTILE_SECRET";
const cache = new Map();

export function groupsOf(policies) {
  const names = new Set();
  for (const p of Array.isArray(policies) ? policies : []) {
    for (const g of Array.isArray(p?.permission_groups) ? p.permission_groups : []) if (typeof g?.name === "string") names.add(g.name);
  }
  return [...names];
}

async function ownList(c, call, account) {
  const base = c.bases.cloudflare;
  try {
    const at = await activeAt(call, base, account);
    if (!at) return { unread: "inactive" };
    const t = await tokenObject(call, base, at.owner, at.id);
    return { groups: groupsOf(t?.policies) };
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    console.error(`${c.log} update: token view: permissions unread: ${e.code}: ${e.message}`);
    return { unread: e.status === 401 || e.status === 403 ? "refused" : "unreachable" };
  }
}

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

async function read(c, s, token, needed) {
  const cf = api(c.bases.cloudflare, s, token);
  const account = `${c.bases.cloudflare}/accounts/${s.account}`;
  const used = uses(c, cf);
  const [list, ...probes] = await Promise.all([ownList(c, cf.call, s.account), ...needed.map((g) => probe(c, cf, account, g, used))]);
  return { probes, list };
}

async function keyOf(c, s, token) {
  const bytes = new TextEncoder().encode([s.account, s.script, c.bases.cloudflare, token].join("\n"));
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
}

async function cached(c, s, token, needed) {
  const key = await keyOf(c, s, token);
  const now = Date.now();
  for (const [k, v] of cache) if (now - v.at >= CACHE_MS) cache.delete(k);
  const hit = cache.get(key);
  if (hit) return hit.read;
  const entry = { at: now, read: read(c, s, token, needed) };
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

function light(g, state, has) {
  const present = state === null ? null : has ? has.includes(g.group) : state === "present" ? true : state === "missing" ? false : null;
  return { group: g.group, required: g.required === true, used: state !== null, probe: state, present };
}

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
  const s = site(c.env);
  if (!s) return { error: "update.needs_deploy", detail: "no CF_ACCOUNT_ID/CF_SCRIPT_NAME" };
  const { probes: answered, list } = await cached(c, s, token, needed);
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
