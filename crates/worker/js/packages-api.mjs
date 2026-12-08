// The packages admin API (docs/ARCHITECTURE.md, Theme and plugin packages; issue #456): file
// upload, theme install, activation and the list. Loaded only for those routes through
// entry.mjs `__plumblogLazy("packages", ...)` (crates/worker/src/lazy_js.rs): the wasm routes the
// request, checks the owner, `theme.manage` and CSRF, and for an install loads the theme as the
// site would (Theme::load: templates, options, styles); this module gets plain values, never a
// cookie or a token, and answers `{body, logs?}` or `{error, detail, field?, extra?, logs?}`,
// which the wasm turns into the API's answer and system log lines.
// Rules shared with Rust (the api range, the theme hash) are pinned by
// crates/model/tests/package-cases.json (tools/worker-test/packages-js.test.mjs reads it too).
// scripts/worker-entry ships this file with whole-line comments stripped.
import { readPackage } from "./packages-zip.mjs";
import { API, BLOBS, MAX_DOCUMENT, MAX_FILE_BYTES, MAX_LIST_PAGES, MAX_ROWS, MAX_THEME_UPLOAD, THEME_API, isSha256, packageId, plainObject, themeRef, utf8 } from "./packages.mjs";

const COLUMNS = "kind, id, version, hash, status, installed_at, signed";
// Each holds only while that row exists and is not already active, so a repeated request
// changes nothing. In this order the partial unique indexes hold after every statement: the
// previous slot is freed before the active one moves into it, and the active slot before the
// new theme takes it. Only the first takes ?3: D1 refuses more bindings than a statement uses.
const ACTIVATE = [
  "UPDATE site SET theme_package = ?3, content_version = content_version + 1 WHERE id = 1 AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND status <> 'active')",
  "UPDATE packages SET status = 'installed' WHERE kind = 'theme' AND status = 'previous' AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND status <> 'active')",
  "UPDATE packages SET status = 'previous' WHERE kind = 'theme' AND status = 'active' AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND status <> 'active')",
  "UPDATE packages SET status = 'active' WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND status <> 'active'",
];
// Back to the bundled theme: the active one becomes `previous`. The site row is cleared even
// without an active row, so a value left by a restore cannot pin a theme.
const DEACTIVATE = [
  "UPDATE site SET theme_package = NULL, content_version = content_version + 1 WHERE id = 1 AND (theme_package IS NOT NULL OR EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND status = 'active'))",
  "UPDATE packages SET status = 'installed' WHERE kind = 'theme' AND status = 'previous' AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND status = 'active')",
  "UPDATE packages SET status = 'previous' WHERE kind = 'theme' AND status = 'active'",
];

// A refusal with an API error code (crates/model/src/lib.rs ErrorCode::as_str); the wasm picks
// the status and logs `detail`. `extra`: fields the error body carries besides `error`.
class Fail extends Error {
  constructor(code, detail, field, extra) {
    super(detail);
    this.code = code;
    this.field = field;
    this.extra = extra;
  }
}
const invalid = (field, why) => new Fail("input.invalid", `${field}: ${why}`, field);
const packageInvalid = (detail) => new Fail("package.invalid", detail);
const storage = (what, e) => new Fail("store.failed", `${what}: ${e}`);
const keyChanged = (id, why) => new Fail("package.key_changed", `${id}: ${why}; nothing was stored`);


/** crates/render/src/contract.rs check_api: a missing range passes, else it must include API. */
export function checkApi(v) {
  if (v === undefined) return null;
  const whole = v !== null && typeof v === "object" && !Array.isArray(v) && Object.keys(v).every((k) => k === "min" || k === "max");
  const bound = (k) => (whole && Number.isSafeInteger(v[k]) && v[k] >= 0 && v[k] <= 0xffffffff ? v[k] : null);
  const [min, max] = [bound("min"), bound("max")];
  if (min === null || max === null) return `api: expected { min = N, max = N } with whole numbers from 1, got ${JSON.stringify(v)}`;
  if (min < 1 || max < 1 || min > max) return `api: min ${min} and max ${max} must be from 1, with min not above max`;
  if (min <= API && API <= max) return null;
  return `api: this package runs on API ${min} to ${max}; this blog's API is ${API}`;
}

// Rust orders map keys by their UTF-8 bytes; JS's default sort is by UTF-16 units, which
// differs past U+FFFF.
function byteOrder(a, b) {
  const [x, y] = [utf8.encode(a), utf8.encode(b)];
  for (let i = 0; i < x.length && i < y.length; i++) if (x[i] !== y[i]) return x[i] - y[i];
  return x.length - y.length;
}

/** crates/render/src/pushed.rs PushedTheme::hash_input, as bytes. */
export function hashInput(files, assets) {
  const parts = ["plumblog-theme 1\n"];
  const len = (s) => utf8.encode(s).length;
  for (const p of Object.keys(files).sort(byteOrder)) parts.push(`f ${len(p)} ${p} ${len(files[p])}\n`, files[p], "\n");
  for (const p of Object.keys(assets).sort(byteOrder)) parts.push(`a ${len(p)} ${p} ${assets[p]}\n`);
  return utf8.encode(parts.join(""));
}

const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
export const sha256 = async (bytes) => hex(await crypto.subtle.digest("SHA-256", bytes));

const safePath = (p) => !p.includes("\\") && p.split("/").every((s) => s !== "" && s !== "." && s !== "..");
// serde_json refuses a lone surrogate escape; JSON.parse keeps it.
const wellFormed = (s) => typeof s === "string" && (s.isWellFormed ? s.isWellFormed() : !/[\ud800-\udfff]/.test(s.replace(/[\ud800-\udbff][\udc00-\udfff]/g, "")));
function stringMap(v, what) {
  if (!plainObject(v) || !Object.entries(v).every(([k, s]) => wellFormed(k) && wellFormed(s))) {
    throw packageInvalid(`theme.json: ${what} is not a map of strings`);
  }
  return v;
}

/**
 * The install body checked as crates/worker/src/api/v1/packages.rs `checked` does, up to the
 * theme load itself (templates, options, styles), which only Rust can run.
 * Returns the parsed document and its reference.
 */
export async function checkedDocument(bytes) {
  let text;
  try {
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch {
    throw packageInvalid("the body is not UTF-8");
  }
  let v;
  try {
    v = JSON.parse(text);
  } catch (e) {
    throw packageInvalid(`theme.json: ${e.message}`);
  }
  if (!plainObject(v)) throw packageInvalid("theme.json: not an object");
  const id = typeof v.id === "string" ? v.id : "";
  const pid = packageId(id);
  if (!pid) throw packageInvalid(`id ${JSON.stringify(id)} is not <author>/<name>`);
  // PushedTheme::parse.
  const { api, name, version, hash } = v;
  if (!Number.isInteger(api) || api < 0 || api > 0xffffffff || !wellFormed(name) || !wellFormed(version) || !wellFormed(hash)) {
    throw packageInvalid("theme.json: api, name, version and hash must be a number and strings");
  }
  const files = stringMap(v.files, "files");
  const assets = v.assets === undefined ? {} : stringMap(v.assets, "assets");
  if (api !== THEME_API) throw packageInvalid(`theme.json: api ${api} is not ${THEME_API}; push the theme again with a matching blog`);
  if (name !== pid.name) throw packageInvalid(`theme.json: name ${JSON.stringify(name)} is not the active theme ${JSON.stringify(pid.name)}`);
  if (!isSha256(hash)) throw packageInvalid("theme.json: hash is not 64 lowercase hex digits");
  const bad = [...Object.keys(files), ...Object.keys(assets)].find((p) => !safePath(p));
  if (bad !== undefined) throw packageInvalid(`theme.json: file path ${JSON.stringify(bad)} is not a plain relative path`);
  const noSha = Object.keys(assets).find((p) => !isSha256(assets[p]));
  if (noSha !== undefined) throw packageInvalid(`theme.json: asset ${JSON.stringify(noSha)} has no SHA-256`);
  const ref = themeRef(id, version, hash);
  if (!ref) throw packageInvalid(`version ${JSON.stringify(version)} is not semver`);
  // manifest_matches: the contract fields an install needs in theme.toml.
  let m = null;
  try {
    m = files["theme.toml.json"] === undefined ? null : JSON.parse(files["theme.toml.json"]);
  } catch {
    m = null;
  }
  const field = (k) => (plainObject(m) && typeof m[k] === "string" ? m[k] : undefined);
  if (field("id") !== id) throw packageInvalid(`theme.toml id ${JSON.stringify(field("id") ?? null)} is not ${JSON.stringify(id)}`);
  if (field("version") !== version) throw packageInvalid(`theme.toml version ${JSON.stringify(field("version") ?? null)} is not ${JSON.stringify(version)}`);
  if (!plainObject(m) || m.api === undefined) throw packageInvalid("theme.toml has no api range");
  const got = await sha256(hashInput(files, assets));
  if (got !== hash) throw packageInvalid(`hash ${hash} does not match the content (${got})`);
  // Stored as sent (the reader ignores `id`), so it must fit the reader's cap as it is.
  if (bytes.byteLength > MAX_DOCUMENT) throw packageInvalid(`over ${MAX_DOCUMENT} bytes`);
  // The parts of Theme::load that need no theme engine: the api range and the manifest name.
  const apiError = checkApi(m.api);
  if (apiError) throw packageInvalid(`theme.toml: ${apiError}`);
  if (m.name !== pid.name) throw packageInvalid(`theme name ${JSON.stringify(m.name ?? null)} is not the active theme ${JSON.stringify(pid.name)}`);
  return { id, version, hash, assets, ref };
}

// --- I/O ----------------------------------------------------------------------------------

/** The body (a stream or bytes) as bytes, refused past `max` without reading further. */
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

const rowJson = (r) => ({ kind: r.kind, id: r.id, version: r.version, hash: r.hash, status: r.status, installed_at: r.installed_at, signed: r.signed === 1 });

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

const listJson = (DB) =>
  d1("packages", async () => {
    const r = await DB.prepare(`SELECT ${COLUMNS} FROM packages ORDER BY kind, id, installed_at DESC, version LIMIT ?1`).bind(MAX_ROWS).all();
    return { packages: r.results.map(rowJson) };
  });

// System log lines the wasm writes (crates/syslog EventKind::ThemeChanged), as the Rust handlers did.
const logged = (action, subject) => [{ kind: "theme.changed", subject, fields: [["action", action]] }];

/** Of `want` (sorted SHA-256s), those with no blob in R2: one list call per 1,000 stored files. */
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

/** `bytes` (whose SHA-256 is `sha`) under packages/blobs/. */
async function storeBlob(MEDIA, sha, bytes) {
  const key = BLOBS + sha;
  const r2 = (run) => run().catch((e) => {
    throw storage(key, e?.message ?? e);
  });
  // Bytes already stored are not written again: the key names them.
  if (await r2(() => MEDIA.head(key))) return { body: null };
  await r2(() => MEDIA.put(key, bytes, { httpMetadata: { contentType: "application/octet-stream" } }));
  return { body: null };
}

// The author key pinned to a theme id by its first signed install (migration 0036).
const pinOf = (DB, id) =>
  d1("package_key", async () => {
    const r = await DB.prepare("SELECT key_id, public_key FROM package_keys WHERE kind = 'theme' AND id = ?1").bind(id).all();
    return r.results.at(-1) ?? null;
  });

/** Refuses an install of `id` that its pinned key did not sign (`signer`: null when unsigned). */
async function checkPin(DB, id, signer) {
  const pin = await pinOf(DB, id);
  if (!pin) return;
  if (!signer) throw keyChanged(id, `its key ${pin.key_id} signed it before and this upload is not signed`);
  if (signer.key !== pin.public_key) throw keyChanged(id, `its key ${pin.key_id} signed it before and key ${signer.keyId} signed this upload`);
}

// The row, only if no other key is pinned to the id (?6: the signer's key, or NULL when unsigned,
// which no pinned key matches), so a pin made by a concurrent install still holds.
const INSERT = "INSERT INTO packages (kind, id, version, hash, status, installed_at, signed) SELECT 'theme', ?1, ?2, ?3, 'installed', ?4, ?5 WHERE NOT EXISTS (SELECT 1 FROM package_keys WHERE kind = 'theme' AND id = ?1 AND public_key IS NOT ?6) ON CONFLICT DO NOTHING";
const PIN = "INSERT INTO package_keys (kind, id, key_id, public_key, pinned_at) VALUES ('theme', ?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING";

/**
 * Installs the theme document `bytes` (its files already stored): checked, stored as sent, then
 * its row (and, when signed, the key pin) in one batch. A document this call stored is removed
 * again when no row of that content ends up naming it.
 */
async function install({ DB, MEDIA }, bytes, signer) {
  const doc = await checkedDocument(bytes);
  const { id, version, hash, ref } = doc;
  const existing = await packageRow(DB, "theme", id, version);
  if (existing) return sameVersion(existing, hash);
  await checkPin(DB, id, signer);
  const want = [...new Set(Object.values(doc.assets))].sort();
  const missing = await missingBlobs(MEDIA, want);
  if (missing.length) throw new Fail("package.incomplete", `${missing.length} file(s) not uploaded yet`, undefined, { missing });
  const r2 = (run) => run().catch((e) => {
    throw storage(ref.docKey, e?.message ?? e);
  });
  const had = (await r2(() => MEDIA.head(ref.docKey))) !== null;
  // The bytes as sent.
  await r2(() => MEDIA.put(ref.docKey, bytes, { httpMetadata: { contentType: "application/json" } }));
  // Left alone when a row of this content names it, or when that cannot be read.
  const forget = async () => {
    if (had) return "";
    const row = await packageRow(DB, "theme", id, version).catch(() => ({ hash }));
    if (row?.hash === hash) return "";
    return MEDIA.delete(ref.docKey).then(() => "", (e) => `; the document ${ref.docKey} is left: ${e?.message ?? e}`);
  };
  const now = Date.now();
  const batch = [DB.prepare(INSERT).bind(id, version, hash, now, signer ? 1 : 0, signer?.key ?? null)];
  if (signer) batch.unshift(DB.prepare(PIN).bind(id, signer.keyId, signer.key, now));
  let ins;
  try {
    ins = (await DB.batch(batch)).at(-1);
  } catch (e) {
    throw storage("insert_package", `${e?.message ?? e}${await forget()}`);
  }
  if (ins.meta.changes !== 1) {
    // Another install won the race: its row, or the key it pinned, decides.
    const row = await packageRow(DB, "theme", id, version);
    if (row?.hash === hash) return sameVersion(row, hash);
    const note = await forget();
    if (row) return sameVersion(row, hash);
    await checkPin(DB, id, signer);
    throw storage("insert_package", `row not written${note}`);
  }
  const row = await packageRow(DB, "theme", id, version);
  if (!row) throw storage("package", "row missing after insert");
  return { body: rowJson(row), logs: logged("install", ref.value) };
}

const themePost = async (_input, b, body) => install(b, await readCapped(body, MAX_THEME_UPLOAD), null);

/**
 * A package zip, read as `blog theme verify` does (packages-zip.mjs). Its files are stored (named
 * by their content, so a refused install leaves only bytes a later one may reuse) once its key
 * passes the pin; the document and signer go back to the wasm, which loads the theme and then
 * calls `zip_post`.
 */
async function zipOpen(_input, { DB, MEDIA }, body) {
  const r = await readPackage(await readCapped(body, MAX_FILE_BYTES));
  if (r.error) throw new Fail("package.invalid", `zip: ${r.error}`, undefined, { reason: r.error });
  const { id, document, files, signer } = r.ok;
  await checkPin(DB, id, signer);
  for (const [sha, bytes] of files) await storeBlob(MEDIA, sha, bytes);
  return { document: new TextDecoder("utf-8", { ignoreBOM: true }).decode(document), signer: signer && { keyId: signer.keyId, key: signer.key } };
}

// The signer zip_open answered, as the wasm hands it back.
function signerIn(v) {
  if (v == null) return null;
  if (plainObject(v) && /^[0-9A-F]{16}$/.test(v.keyId) && isSha256(v.key)) return { keyId: v.keyId, key: v.key };
  throw new Fail("internal", `packages: bad signer ${JSON.stringify(v)}`);
}

const zipPost = async ({ json }, b, body) => install(b, await readCapped(body, MAX_THEME_UPLOAD), signerIn(json?.signer));

async function activate({ json: j }, { DB }) {
  const str = (k) => (typeof j?.[k] === "string" ? j[k] : undefined);
  const isDefault = j?.default === true;
  const [id, version] = [str("id"), str("version")];
  let subject;
  if (isDefault && id === undefined && version === undefined) {
    await d1("activate_theme", () => DB.batch(DEACTIVATE.map((sql) => DB.prepare(sql))));
    subject = "default";
  } else if (!isDefault && id !== undefined && version !== undefined) {
    const row = await packageRow(DB, "theme", id, version);
    if (!row) throw new Fail("store.not_found", `theme ${id}@${version} is not installed`);
    const r = themeRef(row.id, row.version, row.hash);
    if (!r) throw storage("package", `bad row ${id}@${version}`);
    await d1("activate_theme", () =>
      DB.batch(ACTIVATE.map((sql, i) => DB.prepare(sql).bind(...(i === 0 ? [row.id, row.version, r.value] : [row.id, row.version])))),
    );
    subject = r.value;
  } else {
    throw invalid("id", "send id and version of an installed theme, or default: true alone");
  }
  return { body: await listJson(DB), logs: logged("activate", subject) };
}

const ROUTES = {
  list: async (_input, { DB }) => ({ body: await listJson(DB) }),
  blob_put: blobPut,
  theme_post: themePost,
  zip_open: zipOpen,
  zip_post: zipPost,
  activate,
};

/**
 * `input`: `{route, params, json, body?}`; `bindings`: `{DB, MEDIA}`; `body`: the request body (a
 * stream or bytes) for blob_put, theme_post and zip_open, else `input.body` (the wasm hands the
 * bytes it already read there). Answers `{body, logs?}` (the wasm sends the route's success
 * status; zip_open answers `{document, signer}` to the wasm instead) or
 * `{error, detail, field?, extra?}`: the same codes and shapes as the API.
 */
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
