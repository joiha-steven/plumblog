// One-click install of an update the daily check found (issue #456, decision
// 2026-12-10-package-update-install), for packages-api.mjs: the plan the wasm acts on, the
// offer's checks on the downloaded zip, and the `update` field of the list. The daily check
// (crates/worker/src/package_updates) writes the cache read here; the wasm fetches the zip from
// the address it cached, never one a request names.
// scripts/worker-entry ships this file with whole-line comments stripped.
import { MAX_ROWS, isSha256, isVersion, packageId, plainObject } from "./packages.mjs";
import { Fail, declaredHosts, serverFacts, sha256 } from "./packages-check.mjs";

// crates/worker/src/package_updates/mod.rs CACHE_KEY, read with the same cap.
const CACHE_KEY = "_plumblog/package-updates/cache.json";
const MAX_CACHE = 1024 * 1024;

/** The cache entry's key: a theme by its id, a plugin as `plugin:<id>` (ids never hold a colon). */
export const cacheKey = (kind, id) => (kind === "plugin" ? `plugin:${id}` : id);

/** The cache's entries by key; empty when missing, too big or unreadable: a list never fails on it. */
export async function readCache(MEDIA) {
  try {
    const obj = await MEDIA.get(CACHE_KEY);
    if (!obj) return {};
    if (obj.size > MAX_CACHE) throw new Error(`${obj.size} bytes, over ${MAX_CACHE}`);
    const doc = JSON.parse(await obj.text());
    return plainObject(doc) && plainObject(doc.packages) ? doc.packages : {};
  } catch (e) {
    console.warn(`package.update_cache_unreadable detail=${e?.message ?? e}`);
    return {};
  }
}

/** The offer of `entry` when it was found for `version`, else null. */
export function offerFor(entry, version) {
  if (!plainObject(entry) || entry.from !== version || !plainObject(entry.update)) return null;
  const u = entry.update;
  const sized = Number.isSafeInteger(u.size) && u.size > 0;
  if (!isVersion(u.version) || typeof u.url !== "string" || !isSha256(u.sha256) || !sized) return null;
  return { version: u.version, url: u.url, sha256: u.sha256, size: u.size, changelog: typeof u.changelog === "string" ? u.changelog : "" };
}

/**
 * List rows with `update: {version, size, changelog}` on the row an update was found for: the
 * id's active row, or, when none of the id is active, the row of the version the check read.
 * `held: true` on one the automatic run left for the owner's yes ([`readHeld`]), `held_token: true` on one it left
 * because it redeploys a running background part, which needs the owner's Cloudflare token.
 */
export function withUpdates(rows, cache, held = new Set()) {
  const active = new Set(rows.filter((r) => r.status === "active").map((r) => `${r.kind} ${r.id}`));
  return rows.map((r) => {
    if (r.status !== "active" && active.has(`${r.kind} ${r.id}`)) return r;
    const o = offerFor(cache[cacheKey(r.kind, r.id)], r.version);
    if (!o) return r;
    const update = { version: o.version, size: o.size, changelog: o.changelog, url: o.url, sha256: o.sha256 };
    if (held.has(`${r.kind}:${r.id}@${o.version}`)) update.held = true;
    // Held for the owner's Cloudflare token (package_auto.rs `TOKEN_MARK`): asks for nothing more.
    else if (held.has(`${r.kind}:${r.id}@${o.version}!token`)) update.held_token = true;
    return { ...r, update };
  });
}

/** A settings row holding a JSON list of strings; empty when unset or unreadable, since a list never fails on it. */
async function readSet(DB, key) {
  try {
    const row = await DB.prepare("SELECT value_json FROM settings WHERE key = ?1").bind(key).first();
    const list = row ? JSON.parse(row.value_json) : [];
    return new Set(Array.isArray(list) ? list.filter((e) => typeof e === "string") : []);
  } catch (e) {
    console.warn(`package.setting_unreadable key=${key} detail=${e?.message ?? e}`);
    return new Set();
  }
}

/**
 * The packages the owner switched automatic patch updates on for (crates/model/src/package_auto.rs
 * `SETTING`): `kind:id` entries.
 */
export const readAuto = (DB) => readSet(DB, "package_auto_update");

/** The automatic updates waiting for the owner's yes (package_auto.rs `HELD_SETTING`): `kind:id@version`. */
export const readHeld = (DB) => readSet(DB, "package_update_held");

/**
 * Whether anonymity mode is on (crates/store anonymity `is_on`: only `true`). A stored update
 * result from before it was switched on is not listed: the mode promises no update traffic, and
 * an update could not be installed anyway.
 */
export async function readAnonymous(DB) {
  try {
    const row = await DB.prepare("SELECT value_json FROM settings WHERE key = 'anonymity'").first();
    return row?.value_json === "true";
  } catch (e) {
    console.warn(`package.anonymity_unreadable detail=${e?.message ?? e}`);
    return false;
  }
}

/** List rows of a switched-on package add `auto_update: true`. */
export const withAuto = (rows, auto) => (auto.size ? rows.map((r) => (auto.has(`${r.kind}:${r.id}`) ? { ...r, auto_update: true } : r)) : rows);

const noUpdate = (what) => new Fail("package.no_update", `${what}: no update was found for the version in place; nothing changed`);

/**
 * `update_plan` `{kind, id}`: the id's rows, the cached offer for the version it was found for
 * (`from`) and whether a key is pinned to the id. The wasm picks the version in place from the
 * rows and checks the offer against it before anything is fetched.
 */
export async function updatePlan({ json: j }, { DB, MEDIA }) {
  const kind = j?.kind;
  const id = j?.id;
  if (kind !== "theme" && kind !== "plugin") throw new Fail("input.invalid", "kind: theme or plugin", "kind");
  if (typeof id !== "string" || !packageId(id)) throw new Fail("input.invalid", "id: <author>/<name>, each 1-40 of a-z, 0-9 and -", "id");
  const read = async (what, sql) => {
    try {
      return (await DB.prepare(sql).bind(kind, id, MAX_ROWS).all()).results;
    } catch (e) {
      throw new Fail("store.failed", `${what}: ${e?.message ?? e}`);
    }
  };
  const rows = await read("packages", "SELECT version, hash, status, signed FROM packages WHERE kind = ?1 AND id = ?2 LIMIT ?3");
  if (!rows.length) throw new Fail("store.not_found", `${kind} ${id} is not installed`);
  const pinned = (await read("package_key", "SELECT key_id FROM package_keys WHERE kind = ?1 AND id = ?2 LIMIT ?3")).length > 0;
  const entry = (await readCache(MEDIA))[cacheKey(kind, id)];
  const from = plainObject(entry) && typeof entry.from === "string" ? entry.from : "";
  const update = offerFor(entry, from);
  if (!update) throw noUpdate(`${kind} ${id}`);
  const row = rows.find((r) => r.version === from);
  if (!row) throw noUpdate(`${kind} ${id}@${from} is no longer installed`);
  return { rows: rows.map((r) => ({ version: r.version, hash: r.hash, status: r.status })), from, update, signed: row.signed === 1, pinned };
}

// crates/render/src/plugin/hosts.rs MAX_HOSTS, once for readers' browsers and once for the
// background part: a list the owner accepts is never longer.
const MAX_HOSTS = 2 * 16;
const MAX_PERMISSIONS = 16;
const listOf = (v, max) => Array.isArray(v) && v.length <= max && v.every((h) => typeof h === "string" && h.length > 0 && h.length <= 253);
export const hostList = (v) => listOf(v, MAX_HOSTS);
export const permissionList = (v) => listOf(v, MAX_PERMISSIONS);

/**
 * zip_open's `expect` as the wasm hands it, or null for a plain upload: the offer, `from` (the
 * version the update replaces) and, for a plugin, `accept_hosts` and `accept_permissions`
 * (null, or what the version adds that the owner said yes to).
 */
export function expectIn(v) {
  if (v == null) return null;
  const offer = plainObject(v) && (v.kind === "theme" || v.kind === "plugin") && packageId(v.id) && isVersion(v.version) && isSha256(v.sha256) && Number.isSafeInteger(v.size) && v.size > 0;
  const ok = offer && isVersion(v.from) && (v.accept_hosts == null || hostList(v.accept_hosts)) && (v.accept_permissions == null || permissionList(v.accept_permissions));
  if (!ok) throw new Fail("internal", `packages: bad expect ${JSON.stringify(v)}`);
  return v;
}

/** What the list shows of a package document (its text): `capabilities.hosts` and `[server]`. */
export function documentFactsIn(text) {
  const doc = JSON.parse(text);
  const m = plainObject(doc) && plainObject(doc.files) && typeof doc.files["plugin.toml.json"] === "string" ? JSON.parse(doc.files["plugin.toml.json"]) : null;
  if (!plainObject(m)) throw new Error("the document has no plugin.toml");
  return { hosts: declaredHosts(m), server: serverFacts(m) };
}

/**
 * What the owner says yes to in a plugin's facts: every outside host it may talk to, from
 * readers' browsers or the background part, and what the background part may read. `null` (an
 * unreadable document) grants nothing, so all of the next version's counts as new.
 */
export const grantsOf = (facts) => ({ hosts: [...(facts?.hosts ?? []), ...(facts?.server?.hosts ?? [])], permissions: facts?.server?.permissions ?? [] });

const added = (next, old) => [...new Set(next.filter((v) => !old.includes(v)))].sort();

/**
 * A plugin update never talks to a new outside host or reads something new without the owner's
 * yes (issue #456 item 4): see [`requireAccepted`]. `old`: the replaced version's grants.
 */
export function checkGrants(document, old, expect) {
  let next;
  try {
    next = grantsOf(documentFactsIn(new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(document)));
  } catch (e) {
    throw offerInvalid("document", `the update's plugin document cannot be read: ${e?.message ?? e}`);
  }
  requireAccepted(next, old, { hosts: expect.accept_hosts, permissions: expect.accept_permissions }, `${expect.id}@${expect.version}`, "installed");
}

/**
 * The one answer to what a plugin version adds over `old` (an update's install, an activation by
 * hand): nothing added, or `accept` (the owner's lists, either null) naming exactly the added
 * hosts and permissions, else 409 `package.hosts_added` with them in `hosts` and
 * `permissions_added`. Removed ones need no question; with none added, `accept` is not looked at.
 */
export function requireAccepted(next, old, accept, what, done) {
  const hosts = added(next.hosts, old.hosts);
  const permissions = added(next.permissions, old.permissions);
  if (hosts.length === 0 && permissions.length === 0) return;
  const same = (got, want) => {
    const set = [...new Set(got ?? [])].sort();
    return set.length === want.length && set.every((v, i) => v === want[i]);
  };
  if (same(accept.hosts, hosts) && same(accept.permissions, permissions)) return;
  const said = [hosts.length ? `outside hosts ${hosts.join(", ")}` : "", permissions.length ? `permissions ${permissions.join(", ")}` : ""].filter(Boolean).join(" and ");
  const asked = accept.hosts || accept.permissions ? "; what was accepted is not that" : "";
  throw new Fail("package.hosts_added", `${what} adds ${said}${asked}; nothing was ${done}`, undefined, { hosts, permissions_added: permissions });
}

const offerInvalid = (reason, detail) => new Fail("package.invalid", `${detail}; nothing was stored`, undefined, { reason });

/**
 * The downloaded zip, read whole (at most the offer's size) and held to the offer's size and
 * SHA-256 before a byte of it is parsed. A read that fails midway is a failed download.
 */
export async function readOffer(body, expect, readCapped) {
  let bytes;
  try {
    bytes = await readCapped(body, expect.size);
  } catch (e) {
    if (e instanceof Fail && e.code === "api.body_too_large") throw offerInvalid("size", `the download is over the ${expect.size} bytes the update offer says`);
    throw new Fail("package.download_failed", `reading the download: ${e?.name ?? "error"}`, undefined, { reason: "network" });
  }
  if (bytes.byteLength !== expect.size) throw offerInvalid("size", `the download is ${bytes.byteLength} bytes, the update offer says ${expect.size}`);
  const got = await sha256(bytes);
  if (got !== expect.sha256) throw offerInvalid("hash", `the download's SHA-256 is ${got}, the update offer says ${expect.sha256}`);
  return bytes;
}

/** An update never changes the package: the zip's kind, id and version must be the offer's. */
export function checkIdentity(pkg, expect) {
  if (pkg.kind !== expect.kind || pkg.id !== expect.id) throw offerInvalid("id", `the update is ${pkg.kind} ${pkg.id}, not ${expect.kind} ${expect.id}`);
  if (pkg.version !== expect.version) throw offerInvalid("version", `the update is version ${pkg.version}, the offer says ${expect.version}`);
}
