import { readPackage } from "./packages-zip.mjs";
import { BLOBS, MAX_FILE_BYTES, MAX_LIST_PAGES, MAX_ROWS, MAX_THEME_UPLOAD, THEME_API, THEME_API_POOL, isSha256, isVersion, packageId, packageRef, plainObject } from "./packages.mjs";
import { Fail, checkedDocument, packageInvalid, sha256 } from "./packages-check.mjs";
import { updateRevert, useRevert } from "./packages-revert.mjs";
import { checkGrants, checkIdentity, documentFactsIn, expectIn, grantsOf, hostList, permissionList, readAuto, readAnonymous, readCache, readHeld, readOffer, requireAccepted, updatePlan, withAuto, withUpdates } from "./packages-update.mjs";

const COLUMNS = "kind, id, version, hash, status, installed_at, signed, stopped";
const ACTIVATE = [
  "UPDATE site SET theme_package = ?3, content_version = content_version + 1 WHERE id = 1 AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND status <> 'active')",
  "UPDATE packages SET status = 'installed' WHERE kind = 'theme' AND status = 'previous' AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND status <> 'active')",
  "UPDATE packages SET status = 'previous' WHERE kind = 'theme' AND status = 'active' AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND status <> 'active')",
  "UPDATE packages SET status = 'active' WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND status <> 'active'",
];
const DEACTIVATE = [
  "UPDATE site SET theme_package = NULL, content_version = content_version + 1 WHERE id = 1 AND (theme_package IS NOT NULL OR EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND status = 'active'))",
  "UPDATE packages SET status = 'installed' WHERE kind = 'theme' AND status = 'previous' AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND status = 'active')",
  "UPDATE packages SET status = 'previous' WHERE kind = 'theme' AND status = 'active'",
];

const MAX_ACTIVE_PLUGINS = 16;
const PLUGIN_REFS = "(WITH RECURSIVE a(id, r) AS (SELECT id, id || '@' || version || '#' || substr(hash, 1, 16) FROM packages WHERE kind = 'plugin' AND status = 'active'), w(id, s) AS (SELECT id, r FROM a WHERE id = (SELECT min(id) FROM a) UNION ALL SELECT a.id, w.s || ',' || a.r FROM w JOIN a ON a.id = (SELECT min(id) FROM a WHERE id > w.id)) SELECT s FROM w WHERE id = (SELECT max(id) FROM a))";
const PLUGIN_SET = `UPDATE site SET plugin_packages = ${PLUGIN_REFS}, content_version = content_version + 1 WHERE id = 1 AND plugin_packages IS NOT ${PLUGIN_REFS}`;
const PLUGIN_FITS = `EXISTS (SELECT 1 FROM packages WHERE kind = 'plugin' AND id = ?1 AND version = ?2 AND status <> 'active') AND NOT EXISTS (SELECT 1 FROM packages WHERE kind = 'plugin' AND status = 'active' AND id <> ?1 AND substr(id, instr(id, '/')) = substr(?1, instr(?1, '/'))) AND (SELECT count(*) FROM packages WHERE kind = 'plugin' AND status = 'active' AND id <> ?1) < ${MAX_ACTIVE_PLUGINS}`;
const PLUGIN_LAST = "EXISTS (SELECT 1 FROM packages WHERE kind = 'plugin' AND id = ?1 AND (status = 'active' OR (stopped = 1 AND version <> ?2)))";
const PLUGIN_ACTIVATE = [
  `UPDATE packages SET status = 'installed' WHERE kind = 'plugin' AND id = ?1 AND status = 'previous' AND ${PLUGIN_LAST} AND ${PLUGIN_FITS}`,
  `UPDATE packages SET status = 'previous' WHERE kind = 'plugin' AND id = ?1 AND status = 'active' AND ${PLUGIN_FITS}`,
  `UPDATE packages SET status = 'previous', stopped = 0 WHERE kind = 'plugin' AND id = ?1 AND stopped = 1 AND version <> ?2 AND ${PLUGIN_FITS}`,
  `UPDATE packages SET status = 'active', stopped = 0 WHERE kind = 'plugin' AND id = ?1 AND version = ?2 AND ${PLUGIN_FITS}`,
  PLUGIN_SET,
];
const PLUGIN_OFF = [
  "UPDATE packages SET status = 'installed', stopped = 1 WHERE kind = 'plugin' AND id = ?1 AND status = 'active'",
  PLUGIN_SET,
];

const invalid = (field, why) => new Fail("input.invalid", `${field}: ${why}`, field);
const storage = (what, e) => new Fail("store.failed", `${what}: ${e}`);
const keyChanged = (id, why) => new Fail("package.key_changed", `${id}: ${why}; nothing was stored`);


async function readCapped(body, max) {
  if (body == null) return new Uint8Array(0);
  if (body instanceof ArrayBuffer || ArrayBuffer.isView(body)) {
    const b = body instanceof ArrayBuffer ? new Uint8Array(body) : new Uint8Array(body.buffer, body.byteOffset, body.byteLength);
    if (b.byteLength > max) throw new Fail("api.body_too_large", `body of ${b.byteLength} bytes > ${max}`);
    return b;
  }
  const reader = body.getReader();
  const chunks = [];
  let n = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    n += value.byteLength;
    if (n > max) {
      await reader.cancel().catch(() => {});
      throw new Fail("api.body_too_large", `body of ${n} bytes > ${max}`);
    }
    chunks.push(value);
  }
  const out = new Uint8Array(n);
  let at = 0;
  for (const c of chunks) {
    out.set(c, at);
    at += c.byteLength;
  }
  return out;
}

const rowJson = (r) => ({ kind: r.kind, id: r.id, version: r.version, hash: r.hash, status: r.status, installed_at: r.installed_at, signed: r.signed === 1, ...(r.stopped === 1 ? { stopped: true } : {}) });

async function d1(what, run) {
  try {
    return await run();
  } catch (e) {
    throw storage(what, e?.message ?? e);
  }
}

const packageRow = (DB, kind, id, version) =>
  d1("package", async () => {
    const r = await DB.prepare(`SELECT ${COLUMNS} FROM packages WHERE kind = ?1 AND id = ?2 AND version = ?3`).bind(kind, id, version).all();
    return r.results.at(-1) ?? null;
  });

const listRows = (DB) =>
  d1("packages", async () => {
    const r = await DB.prepare(`SELECT ${COLUMNS} FROM packages ORDER BY kind, id, installed_at DESC, version LIMIT ?1`).bind(MAX_ROWS).all();
    return r.results;
  });

const FACTS_CACHE = new Map();
const MAX_CONCURRENT_READS = 6;

async function readFacts(MEDIA, docKey) {
  const obj = await MEDIA.get(docKey);
  if (!obj) throw packageInvalid("the document is not in storage");
  return documentFactsIn(new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(await obj.arrayBuffer()));
}

async function documentFacts(MEDIA, row) {
  const ref = packageRef("plugin", row.id, row.version, row.hash);
  try {
    if (!ref) throw packageInvalid("bad package reference");
    const hit = FACTS_CACHE.get(ref.docKey);
    if (hit) return hit;
    const facts = await readFacts(MEDIA, ref.docKey);
    FACTS_CACHE.set(ref.docKey, facts);
    return facts;
  } catch (e) {
    console.warn(`plugin.package_invalid package=${ref?.value ?? `${row.id}@${row.version}`} detail=${e?.message ?? e}; the list shows no hosts for it`);
    return null;
  }
}

const documentGrants = async (MEDIA, row) => grantsOf(row ? await documentFacts(MEDIA, row) : null);

async function pooled(items, limit, fn) {
  const out = new Array(items.length);
  let next = 0;
  const worker = async () => {
    while (next < items.length) {
      const i = next++;
      out[i] = await fn(items[i]);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
  return out;
}

async function withoutOff(DB, held) {
  const { results } = await DB.prepare("SELECT id FROM plugins WHERE enabled = 1").all();
  const on = new Set(results.map((r) => r.id));
  return new Set([...held].filter((e) => !e.endsWith("!token") || on.has(e.slice(e.indexOf("/") + 1, e.indexOf("@")))));
}

async function listJson(DB, MEDIA) {
  const [rows, stored, auto, anonymous, held] = await Promise.all([listRows(DB), readCache(MEDIA), readAuto(DB), readAnonymous(DB), readHeld(DB)]);
  const cache = anonymous ? {} : stored;
  const plugins = [...new Map(rows.filter((r) => r.kind === "plugin").map((r) => [r.hash, r])).values()];
  const facts = new Map();
  await pooled(plugins, MAX_CONCURRENT_READS, async (r) => facts.set(r.hash, await documentFacts(MEDIA, r)));
  const listed = rows.map((r) => {
    if (r.kind !== "plugin") return rowJson(r);
    const f = facts.get(r.hash);
    return { ...rowJson(r), hosts: f?.hosts ?? null, ...(f?.server ? { server: f.server } : {}) };
  });
  const waiting = [...held].some((e) => e.endsWith("!token"));
  return { theme_api: { min: THEME_API, max: THEME_API_POOL }, packages: withAuto(withUpdates(listed, cache, waiting ? await withoutOff(DB, held) : held), auto) };
}

const logged = (action, subject, kind = "theme") => [{ kind: `${kind}.changed`, subject, fields: [["action", action]] }];

async function missingBlobs(MEDIA, want) {
  let left = want;
  let cursor;
  for (let page = 0; page < MAX_LIST_PAGES; page++) {
    if (left.length === 0) break;
    const r = await MEDIA.list(cursor === undefined ? { prefix: BLOBS } : { prefix: BLOBS, cursor }).catch((e) => {
      throw storage(BLOBS, e?.message ?? e);
    });
    const seen = new Set(r.objects.map((o) => o.key.slice(BLOBS.length)));
    left = left.filter((w) => !seen.has(w));
    if (!(r.truncated && r.cursor)) return left;
    cursor = r.cursor;
  }
  if (left.length === 0) return left;
  throw storage(BLOBS, `more than ${MAX_LIST_PAGES} list pages of files`);
}

function sameVersion(row, hash) {
  if (row.hash === hash) return { body: rowJson(row) };
  throw new Fail("store.conflict", `${row.id}@${row.version} is installed with other content; give the new one another version`);
}

async function blobPut({ params }, { MEDIA }, body) {
  const sha = typeof params?.sha === "string" ? params.sha : "";
  if (!isSha256(sha)) throw invalid("sha", "64 lowercase hex digits");
  const bytes = await readCapped(body, MAX_FILE_BYTES);
  const got = await sha256(bytes);
  if (got !== sha) throw packageInvalid(`the body's SHA-256 is ${got}, not ${sha}; nothing was stored`);
  return storeBlob(MEDIA, sha, bytes);
}

async function storeBlob(MEDIA, sha, bytes) {
  const key = BLOBS + sha;
  const r2 = (run) => run().catch((e) => {
    throw storage(key, e?.message ?? e);
  });
  if (await r2(() => MEDIA.head(key))) return { body: null };
  await r2(() => MEDIA.put(key, bytes, { httpMetadata: { contentType: "application/octet-stream" } }));
  return { body: null };
}

const pinOf = (DB, kind, id) =>
  d1("package_key", async () => {
    const r = await DB.prepare("SELECT key_id, public_key FROM package_keys WHERE kind = ?2 AND id = ?1").bind(id, kind).all();
    return r.results.at(-1) ?? null;
  });

async function checkPin(DB, kind, id, signer) {
  const pin = await pinOf(DB, kind, id);
  if (!pin) return;
  if (!signer) throw keyChanged(id, `its key ${pin.key_id} signed it before and this upload is not signed`);
  if (signer.key !== pin.public_key) throw keyChanged(id, `its key ${pin.key_id} signed it before and key ${signer.keyId} signed this upload`);
}

const INSERT = "INSERT INTO packages (kind, id, version, hash, status, installed_at, signed) SELECT ?7, ?1, ?2, ?3, 'installed', ?4, ?5 WHERE NOT EXISTS (SELECT 1 FROM package_keys WHERE kind = ?7 AND id = ?1 AND public_key IS NOT ?6) ON CONFLICT DO NOTHING";
const SIGN = "UPDATE packages SET signed = 1 WHERE kind = ?5 AND id = ?1 AND version = ?2 AND hash = ?3 AND signed = 0 AND NOT EXISTS (SELECT 1 FROM package_keys WHERE kind = ?5 AND id = ?1 AND public_key IS NOT ?4)";
const PIN = "INSERT INTO package_keys (kind, id, key_id, public_key, pinned_at) SELECT ?7, ?1, ?2, ?3, ?4 FROM packages WHERE kind = ?7 AND id = ?1 AND version = ?5 AND hash = ?6 AND signed = 1 ON CONFLICT DO NOTHING";
const pinFor = (DB, kind, id, version, hash, signer, now) => DB.prepare(PIN).bind(id, signer.keyId, signer.key, now, version, hash, kind);

async function again(DB, row, hash, signer, ensure) {
  if (row.hash === hash) await ensure();
  if (row.hash !== hash || !signer || row.signed === 1) return sameVersion(row, hash);
  const sign = DB.prepare(SIGN).bind(row.id, row.version, hash, signer.key, row.kind);
  await d1("sign_package", () => DB.batch([sign, pinFor(DB, row.kind, row.id, row.version, hash, signer, Date.now())]));
  await checkPin(DB, row.kind, row.id, signer);
  return sameVersion((await packageRow(DB, row.kind, row.id, row.version)) ?? row, hash);
}

async function install(b, bytes, signer, kind) {
  const doc = await checkedDocument(bytes, kind);
  const out = await installChecked(b, bytes, signer, doc);
  if (kind === "plugin" && plainObject(out.body)) out.body = { ...out.body, hosts: doc.hosts, slots: doc.slots, ...(doc.server ? { server: doc.server } : {}) };
  return out;
}

async function installChecked({ DB, MEDIA }, bytes, signer, doc) {
  const { kind, id, version, hash, ref } = doc;
  await checkPin(DB, kind, id, signer);
  const r2 = (run) => run().catch((e) => {
    throw storage(ref.docKey, e?.message ?? e);
  });
  const put = () => r2(() => MEDIA.put(ref.docKey, bytes, { httpMetadata: { contentType: "application/json" } }));
  const ensure = async () => {
    if ((await r2(() => MEDIA.head(ref.docKey))) === null) await put();
  };
  const existing = await packageRow(DB, kind, id, version);
  if (existing) return again(DB, existing, hash, signer, ensure);
  const want = [...new Set(Object.values(doc.assets))].sort();
  const missing = await missingBlobs(MEDIA, want);
  if (missing.length) throw new Fail("package.incomplete", `${missing.length} file(s) not uploaded yet`, undefined, { missing });
  const had = (await r2(() => MEDIA.head(ref.docKey))) !== null;
  await put();
  const named = async () => (await packageRow(DB, kind, id, version).catch(() => ({ hash })))?.hash === hash;
  const forget = async () => {
    if (had || (await named())) return "";
    const gone = await MEDIA.delete(ref.docKey).then(() => "", (e) => `; the document ${ref.docKey} is left: ${e?.message ?? e}`);
    if (!gone && (await named())) await put();
    return gone;
  };
  const now = Date.now();
  const batch = [DB.prepare(INSERT).bind(id, version, hash, now, signer ? 1 : 0, signer?.key ?? null, kind)];
  if (signer) batch.push(pinFor(DB, kind, id, version, hash, signer, now));
  let ins;
  try {
    ins = (await DB.batch(batch))[0];
  } catch (e) {
    throw storage("insert_package", `${e?.message ?? e}${await forget()}`);
  }
  if (ins.meta.changes !== 1) {
    const row = await packageRow(DB, kind, id, version);
    if (row?.hash === hash) return again(DB, row, hash, signer, ensure);
    const note = await forget();
    if (row) return sameVersion(row, hash);
    await checkPin(DB, kind, id, signer);
    throw storage("insert_package", `row not written${note}`);
  }
  await ensure();
  const swept = await missingBlobs(MEDIA, want);
  if (swept.length) {
    await d1("insert_package", () => DB.prepare(`${REMOVE} AND hash = ?4`).bind(kind, id, version, hash).run());
    const note = await forget();
    console.warn(`package.install_undone package=${ref.value} missing=${swept.join(",")}${note}`);
    throw new Fail("package.incomplete", `${swept.length} file(s) were removed while installing; upload them again`, undefined, { missing: swept });
  }
  const row = await packageRow(DB, kind, id, version);
  if (!row) throw storage("package", "row missing after insert");
  return { body: rowJson(row), logs: logged("install", ref.value, kind) };
}

const themePost = async (_input, b, body) => install(b, await readCapped(body, MAX_THEME_UPLOAD), null, "theme");

async function zipOpen({ json }, { DB, MEDIA }, body) {
  const expect = expectIn(json?.expect);
  const r = await readPackage(expect ? await readOffer(body, expect, readCapped) : await readCapped(body, MAX_FILE_BYTES));
  if (r.error) throw new Fail("package.invalid", `zip: ${r.error}`, undefined, { reason: r.error });
  if (expect) checkIdentity(r.ok, expect);
  const { kind, id, document, files, signer } = r.ok;
  await checkPin(DB, kind, id, signer);
  if (expect?.kind === "plugin") checkGrants(document, await replacedGrants(DB, MEDIA, id, expect.from), expect);
  for (const [sha, bytes] of files) await storeBlob(MEDIA, sha, bytes);
  return { kind, document: new TextDecoder("utf-8", { ignoreBOM: true }).decode(document), signer: signer && { keyId: signer.keyId, key: signer.key } };
}

const replacedGrants = async (DB, MEDIA, id, from) => documentGrants(MEDIA, await packageRow(DB, "plugin", id, from));

function signerIn(v) {
  if (v == null) return null;
  if (plainObject(v) && /^[0-9A-F]{16}$/.test(v.keyId) && isSha256(v.key)) return { keyId: v.keyId, key: v.key };
  throw new Fail("internal", `packages: bad signer ${JSON.stringify(v)}`);
}

function kindIn(v) {
  if (v === "theme" || v === "plugin") return v;
  throw new Fail("internal", `packages: bad kind ${JSON.stringify(v)}`);
}

const zipPost = async ({ json }, b, body) => install(b, await readCapped(body, MAX_THEME_UPLOAD), signerIn(json?.signer), kindIn(json?.kind));

async function activateTheme(DB, id, version) {
  const row = await packageRow(DB, "theme", id, version);
  if (!row) throw new Fail("store.not_found", `theme ${id}@${version} is not installed`);
  const r = packageRef("theme", row.id, row.version, row.hash);
  if (!r) throw storage("package", `bad row ${id}@${version}`);
  await d1("activate_theme", () =>
    DB.batch(ACTIVATE.map((sql, i) => DB.prepare(sql).bind(...(i === 0 ? [row.id, row.version, r.value] : [row.id, row.version])))),
  );
  return r.value;
}

async function useBefore(DB, id, version) {
  const row = await packageRow(DB, "theme", id, version);
  if (!row || row.status === "active") return null;
  const one = (status) => d1("packages", async () => (await DB.prepare("SELECT id, version FROM packages WHERE kind = 'theme' AND status = ?1").bind(status).all()).results[0]);
  const [from, pushed] = await Promise.all([one("active"), one("previous")]);
  return { ...(from ? { from_id: from.id, from_version: from.version } : {}), ...(pushed ? { pushed_id: pushed.id, pushed_version: pushed.version } : {}) };
}

async function activate({ json: j }, { DB, MEDIA }) {
  const str = (k) => (typeof j?.[k] === "string" ? j[k] : undefined);
  const isDefault = j?.default === true;
  const [id, version] = [str("id"), str("version")];
  let [subject, extra] = [undefined, {}];
  if (isDefault && id === undefined && version === undefined) {
    await d1("activate_theme", () => DB.batch(DEACTIVATE.map((sql) => DB.prepare(sql))));
    subject = "default";
  } else if (!isDefault && id !== undefined && version !== undefined) {
    const before = await useBefore(DB, id, version);
    subject = await activateTheme(DB, id, version);
    if (before) extra = { activated: subject, activated_id: id, activated_version: version, ...before };
  } else {
    throw invalid("id", "send id and version of an installed theme, or default: true alone");
  }
  return { body: await listJson(DB, MEDIA), logs: logged("activate", subject), ...extra };
}

async function pluginRefusal(DB, id, version) {
  const name = id.slice(id.indexOf("/"));
  const active = await d1("packages", async () => (await DB.prepare("SELECT id FROM packages WHERE kind = 'plugin' AND status = 'active' AND id <> ?1").bind(id).all()).results);
  const twin = active.find((r) => r.id.slice(r.id.indexOf("/")) === name);
  if (twin) return new Fail("store.conflict", `another active plugin is called ${name.slice(1)} (${twin.id}); stop using it first`);
  if (active.length >= MAX_ACTIVE_PLUGINS) return new Fail("store.conflict", `${MAX_ACTIVE_PLUGINS} plugins are active already; stop using one first`);
  return new Fail("store.conflict", `plugin ${id}@${version} changed while it was being activated; try again`);
}

async function pluginActivate({ json: j }, { DB, MEDIA }) {
  const str = (k) => (typeof j?.[k] === "string" ? j[k] : undefined);
  const [id, version, off] = [str("id"), str("version"), j?.off === true];
  if (id === undefined || (off ? version !== undefined : version === undefined)) {
    throw invalid("id", "send id and version of an installed plugin, or id and off: true");
  }
  const bind = (sql, args) => (sql === PLUGIN_SET ? DB.prepare(sql) : DB.prepare(sql).bind(...args));
  if (off) {
    const rows = await d1("packages", async () => (await DB.prepare("SELECT 1 FROM packages WHERE kind = 'plugin' AND id = ?1 LIMIT 1").bind(id).all()).results);
    if (rows.length === 0) throw new Fail("store.not_found", `plugin ${id} is not installed`);
    await d1("activate_plugin", () => DB.batch(PLUGIN_OFF.map((sql) => bind(sql, [id]))));
    return { body: await listJson(DB, MEDIA), logs: logged("deactivate", id, "plugin") };
  }
  const accept = j?.accept_hosts ?? null;
  if (accept !== null && !hostList(accept)) throw invalid("accept_hosts", "a list of hostnames");
  const permissions = j?.accept_permissions ?? null;
  if (permissions !== null && !permissionList(permissions)) throw invalid("accept_permissions", "a list of permission names");
  if (j?.restore !== true) await checkActivation(DB, MEDIA, id, version, { hosts: accept, permissions });
  const subject = await activatePlugin(DB, id, version);
  return { body: await listJson(DB, MEDIA), logs: logged("activate", subject, "plugin") };
}

async function checkActivation(DB, MEDIA, id, version, accept) {
  const sql = `SELECT ${COLUMNS} FROM packages WHERE kind = 'plugin' AND id = ?1 AND (status IN ('active', 'previous') OR stopped = 1 OR version = ?2)`;
  const rows = await d1("packages", async () => (await DB.prepare(sql).bind(id, version).all()).results);
  const row = rows.find((r) => r.version === version);
  if (!row) throw new Fail("store.not_found", `plugin ${id}@${version} is not installed`);
  const base = rows.find((r) => r.status === "active") ?? rows.find((r) => r.stopped === 1) ?? rows.find((r) => r.status === "previous");
  if (!base || base.version === version) return;
  const next = await documentFacts(MEDIA, row);
  if (next === null) throw new Fail("package.invalid", `the plugin document of ${id}@${version} cannot be read; nothing was activated`, undefined, { reason: "document" });
  requireAccepted(grantsOf(next), await documentGrants(MEDIA, base), accept, `${id}@${version}`, "activated");
}

async function activatePlugin(DB, id, version) {
  const row = await packageRow(DB, "plugin", id, version);
  if (!row) throw new Fail("store.not_found", `plugin ${id}@${version} is not installed`);
  const r = packageRef("plugin", row.id, row.version, row.hash);
  if (!r) throw storage("package", `bad row ${id}@${version}`);
  const bind = (sql) => (sql === PLUGIN_SET ? DB.prepare(sql) : DB.prepare(sql).bind(id, version));
  await d1("activate_plugin", () => DB.batch(PLUGIN_ACTIVATE.map(bind)));
  if ((await packageRow(DB, "plugin", id, version))?.status !== "active") throw await pluginRefusal(DB, id, version);
  return r.value;
}

async function updateFinish({ json: j }, { DB, MEDIA }) {
  const kind = kindIn(j?.kind);
  const [id, version, from] = [j?.id, j?.version, j?.from];
  if (![id, version, from].every((v) => typeof v === "string")) throw new Fail("internal", "packages: update_finish needs id, version and from");
  const row = await packageRow(DB, kind, id, version);
  const r = row && packageRef(kind, row.id, row.version, row.hash);
  if (!r) throw storage("package", `${kind} ${id}@${version} missing after its install`);
  const wasActive = (await packageRow(DB, kind, id, from))?.status === "active";
  const pushed = wasActive && kind === "theme" ? await DB.prepare("SELECT id, version FROM packages WHERE kind = 'theme' AND status = 'previous'").first() : null;
  if (wasActive) await (kind === "theme" ? activateTheme(DB, id, version) : activatePlugin(DB, id, version));
  return { body: await listJson(DB, MEDIA), logs: logged("update", r.value, kind), ...(wasActive ? { activated: r.value } : {}), ...(pushed ? { pushed_id: pushed.id, pushed_version: pushed.version } : {}) };
}


const REMOVE = "DELETE FROM packages WHERE kind = ?1 AND id = ?2 AND version = ?3 AND status = 'installed' AND stopped = 0";
const SWITCHED_OFF = "NOT EXISTS (SELECT 1 FROM plugins WHERE id = substr(?2, instr(?2, '/') + 1) AND enabled = 1)";
const ONLY_VERSION = "NOT EXISTS (SELECT 1 FROM packages o WHERE o.kind = ?1 AND o.id = ?2 AND o.version <> ?3)";
const REMOVE_PLUGIN = `DELETE FROM packages WHERE kind = ?1 AND id = ?2 AND version = ?3 AND status = ?4 AND (status <> 'active' OR (?5 = 1 AND ${SWITCHED_OFF} AND ${ONLY_VERSION}))`;
const FORGET_SWITCH = "DELETE FROM plugins WHERE id = substr(?2, instr(?2, '/') + 1) AND enabled = 0 AND NOT EXISTS (SELECT 1 FROM packages o WHERE o.kind = ?1 AND substr(o.id, instr(o.id, '/') + 1) = plugins.id)";
const FORGET_OPTIONS = "DELETE FROM extension_options WHERE owner_kind = 'plugin' AND owner_id = substr(?2, instr(?2, '/') + 1) AND NOT EXISTS (SELECT 1 FROM plugins WHERE id = owner_id AND enabled = 1) AND NOT EXISTS (SELECT 1 FROM packages o WHERE o.kind = ?1 AND substr(o.id, instr(o.id, '/') + 1) = owner_id)";
async function removable(DB, kind, row, whole) {
  if (kind !== "plugin") return { held: held(row) };
  if (!whole) return { held: row.status === "active" };
  const q = `SELECT ${ONLY_VERSION} lone, ${SWITCHED_OFF} off`;
  const r = await d1("package_siblings", () => DB.prepare(q).bind(kind, row.id, row.version).first());
  return { held: row.status === "active" && !(r.lone === 1 && r.off === 1) };
}
const ORPHAN_AGE_MS = 60 * 60 * 1000;
const BLOBS_CACHE = new Map();

const inUse = (what, row) => new Fail("package.in_use", `${what} is ${row.status === "active" ? "in use" : row.status === "previous" ? "the rollback version" : "the stopped version, kept to use again"}; switch away from it first`);
const held = (row) => row.status !== "installed" || row.stopped === 1;
const blobsIn = (text) => {
  const doc = JSON.parse(text);
  if (!plainObject(doc)) throw new Error("the document is not an object");
  return plainObject(doc.assets) ? [...new Set(Object.values(doc.assets).filter(isSha256))] : [];
};

async function documentBlobs(MEDIA, docKey) {
  const hit = BLOBS_CACHE.get(docKey);
  if (hit) return hit;
  const obj = await MEDIA.get(docKey);
  if (!obj) throw new Error("the document is not in storage");
  const shas = blobsIn(await obj.text());
  BLOBS_CACHE.set(docKey, shas);
  return shas;
}

async function namedBlobs(DB, MEDIA) {
  const rows = await listRows(DB);
  if (rows.length >= MAX_ROWS) return { why: `${MAX_ROWS} or more packages; not all were read` };
  const named = new Map();
  let why;
  await pooled(rows, MAX_CONCURRENT_READS, async (r) => {
    const ref = packageRef(r.kind, r.id, r.version, r.hash);
    try {
      if (!ref) throw new Error("bad package reference");
      named.set(ref.value, await documentBlobs(MEDIA, ref.docKey));
    } catch (e) {
      why ??= `${r.kind} ${r.id}@${r.version} unreadable: ${e?.message ?? e}`;
    }
  });
  return why ? { why } : { named };
}
const usedIn = (named) => new Set([...named.values()].flat());

async function oldOrphans(MEDIA, used) {
  const out = [];
  const before = Date.now() - ORPHAN_AGE_MS;
  let cursor;
  for (let page = 0; page < MAX_LIST_PAGES; page++) {
    const r = await MEDIA.list(cursor === undefined ? { prefix: BLOBS } : { prefix: BLOBS, cursor });
    for (const o of r.objects) {
      const sha = o.key.slice(BLOBS.length);
      if (!used.has(sha) && new Date(o.uploaded).getTime() < before) out.push(sha);
    }
    if (!(r.truncated && r.cursor)) break;
    cursor = r.cursor;
  }
  return out;
}

async function sweepBlobs(DB, MEDIA, candidates) {
  let left = candidates;
  try {
    const first = await namedBlobs(DB, MEDIA);
    if (first.why) {
      console.warn(`package.blob_kept reason=${first.why}; no file was deleted`);
      return { left: "files", broken: [] };
    }
    const orphans = await oldOrphans(MEDIA, usedIn(first.named)).catch((e) => {
      console.warn(`package.blob_kept reason=listing files failed: ${e?.message ?? e}; older orphans wait for a later remove`);
      return [];
    });
    if (!candidates.length && !orphans.length) return { left: "", broken: [] };
    const late = await namedBlobs(DB, MEDIA);
    if (late.why) {
      console.warn(`package.blob_kept reason=${late.why}; no file was deleted`);
      return { left: "files", broken: [] };
    }
    const used = usedIn(late.named);
    const doomed = [...new Set([...candidates, ...orphans])].filter((s) => !used.has(s));
    left = doomed;
    for (let i = 0; i < doomed.length; i += 1000) {
      await MEDIA.delete(doomed.slice(i, i + 1000).map((s) => BLOBS + s));
      left = doomed.slice(i + 1000);
    }
    const broken = doomed.length ? await warnMissing(DB, MEDIA, late.named, new Set(doomed)).catch((e) => {
      console.warn(`package.blob_missing check failed: ${e?.message ?? e}; the files were deleted`);
      return [];
    }) : [];
    return { left: "", broken };
  } catch (e) {
    console.warn(`package.blob_orphan hashes=${left.join(",") || "none"} detail=${e?.message ?? e}; a later remove deletes what it can prove unused`);
    return { left: "files", broken: [] };
  }
}

async function warnMissing(DB, MEDIA, seen, gone) {
  const now = await namedBlobs(DB, MEDIA);
  const broken = [];
  for (const [pkg, shas] of now.named ?? []) {
    const hit = seen.has(pkg) ? [] : shas.filter((s) => gone.has(s));
    if (!hit.length) continue;
    console.warn(`package.blob_missing package=${pkg} hashes=${hit.join(",")}; install its zip again`);
    broken.push(pkg);
  }
  return broken;
}

async function dropDocument(DB, MEDIA, row, ref, bytes) {
  try {
    await MEDIA.delete(ref.docKey);
  } catch (e) {
    console.warn(`package.document_left key=${ref.docKey} detail=${e?.message ?? e}; the row is removed`);
    return "document";
  }
  const named = await packageRow(DB, row.kind, row.id, row.version).then((r) => r?.hash === row.hash, () => true);
  if (named && bytes) await MEDIA.put(ref.docKey, bytes, { httpMetadata: { contentType: "application/json" } }).catch((e) => console.warn(`package.document_missing key=${ref.docKey} detail=${e?.message ?? e}`));
  return "";
}

function removedBlobs(ref, bytes) {
  try {
    if (!bytes) throw new Error("the document is not in storage");
    return blobsIn(new TextDecoder().decode(bytes));
  } catch (e) {
    console.warn(`package.blob_kept key=${ref.docKey} detail=${e?.message ?? e}; its files go once a later remove finds them over an hour old`);
    return null;
  }
}

async function remove({ params: p }, { DB, MEDIA }) {
  const kind = kindIn(p?.kind);
  const [id, version] = [`${p?.author}/${p?.name}`, p?.version];
  if (!packageId(id)) throw invalid("id", "<author>/<name>, each 1-40 of a-z, 0-9 and -");
  if (!isVersion(version)) throw invalid("version", "a semver version");
  const what = `${kind} ${id}@${version}`;
  const row = await packageRow(DB, kind, id, version);
  if (!row) throw new Fail("store.not_found", `${what} is not installed`);
  const whole = p?.whole === true;
  const { held: refused } = await removable(DB, kind, row, whole);
  if (refused) throw inUse(what, row);
  const ref = packageRef(kind, row.id, row.version, row.hash);
  if (!ref) throw storage("package", `bad row ${id}@${version}`);
  const bytes = await MEDIA.get(ref.docKey).then((o) => o && o.arrayBuffer()).catch(() => null);
  const del = kind === "plugin"
    ? (await d1("remove_package", () => DB.batch([DB.prepare(REMOVE_PLUGIN).bind(kind, id, version, row.status, whole ? 1 : 0), DB.prepare(PLUGIN_SET), DB.prepare(FORGET_SWITCH).bind(kind, id), DB.prepare(FORGET_OPTIONS).bind(kind, id)])))[0]
    : await d1("remove_package", () => DB.prepare(REMOVE).bind(kind, id, version).run());
  if (del.meta.changes !== 1) {
    const now = await packageRow(DB, kind, id, version);
    if (!now) throw new Fail("store.not_found", `${what} is not installed`);
    const activated = kind === "plugin" && now.status === "active" && row.status !== "active";
    if (activated || (await removable(DB, kind, now, whole)).held) throw inUse(what, now);
    throw new Fail("store.conflict", `${what} changed while it was being removed; try again`);
  }
  FACTS_CACHE.delete(ref.docKey);
  BLOBS_CACHE.delete(ref.docKey);
  const candidates = removedBlobs(ref, bytes);
  const swept = await sweepBlobs(DB, MEDIA, candidates ?? []);
  const left = [await dropDocument(DB, MEDIA, row, ref, bytes), candidates ? swept.left : "files"].filter(Boolean);
  const fields = [["action", "remove"], ...(left.length ? [["left", left.join(",")]] : [])];
  if (swept.broken.length) fields.push(["reinstall", swept.broken.join(",")]);
  return { body: await listJson(DB, MEDIA), logs: [{ kind: `${kind}.changed`, subject: ref.value, fields }] };
}

const KIT = { packageRow, listJson };
const ROUTES = {
  list: async (_input, { DB, MEDIA }) => ({ body: await listJson(DB, MEDIA) }),
  blob_put: blobPut,
  theme_post: themePost,
  zip_open: zipOpen,
  zip_post: zipPost,
  activate,
  plugin_activate: pluginActivate,
  remove,
  update_plan: updatePlan,
  update_finish: updateFinish,
  update_revert: (i, b) => updateRevert(i, b, KIT),
  use_revert: (i, b) => useRevert(i, b, KIT),
};

export async function handle(input, bindings, body) {
  const run = ROUTES[input?.route];
  try {
    if (!run) throw new Fail("internal", `packages: unknown route ${JSON.stringify(input?.route)}`);
    return await run(input, bindings, body ?? input.body);
  } catch (e) {
    const f = e instanceof Fail ? e : new Fail("internal", `packages: ${e?.stack ?? e}`);
    const out = { error: f.code, detail: f.message };
    if (f.field !== undefined) out.field = f.field;
    if (f.extra !== undefined) out.extra = f.extra;
    return out;
  }
}
