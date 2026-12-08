// The packages admin API (docs/ARCHITECTURE.md, Theme and plugin packages; issue #456): file
// upload, theme install, activation and the list. Loaded only for those routes through
// entry.mjs `__plumblogLazy("packages", ...)` (crates/worker/src/lazy_js.rs): the wasm routes the
// request, checks the owner, `theme.manage` and CSRF, and for an install loads the theme as the
// site would (Theme::load: templates, options, styles); this module gets plain values, never a
// cookie or a token, and answers `{body, logs?}` or `{error, detail, field?, extra?, logs?}`,
// which the wasm turns into the API's answer and system log lines.
// The document's own checks are in packages-check.mjs, the zip reader in packages-zip.mjs.
// scripts/worker-entry ships this file with whole-line comments stripped.
import { readPackage } from "./packages-zip.mjs";
import { BLOBS, MAX_FILE_BYTES, MAX_LIST_PAGES, MAX_ROWS, MAX_THEME_UPLOAD, isSha256, plainObject, themeRef } from "./packages.mjs";
import { Fail, checkedDocument, packageInvalid, sha256 } from "./packages-check.mjs";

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

const invalid = (field, why) => new Fail("input.invalid", `${field}: ${why}`, field);
const storage = (what, e) => new Fail("store.failed", `${what}: ${e}`);
const keyChanged = (id, why) => new Fail("package.key_changed", `${id}: ${why}; nothing was stored`);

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
// The same content installed unsigned before, now proven signed (?4: the signer's key).
const SIGN = "UPDATE packages SET signed = 1 WHERE kind = 'theme' AND id = ?1 AND version = ?2 AND hash = ?3 AND signed = 0 AND NOT EXISTS (SELECT 1 FROM package_keys WHERE kind = 'theme' AND id = ?1 AND public_key IS NOT ?4)";
// The pin, only when this content's row stands signed after the statements before it: a row an
// unsigned install wrote first never gets a key pinned beside it.
const PIN = "INSERT INTO package_keys (kind, id, key_id, public_key, pinned_at) SELECT 'theme', ?1, ?2, ?3, ?4 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?5 AND hash = ?6 AND signed = 1 ON CONFLICT DO NOTHING";
const pinFor = (DB, id, version, hash, signer, now) => DB.prepare(PIN).bind(id, signer.keyId, signer.key, now, version, hash);

/**
 * An install of content already installed: the same row, its document put back if it is gone (an
 * earlier try may have failed between its row and its document check); a signed one pins its
 * key now.
 */
async function again(DB, row, hash, signer, ensure) {
  if (row.hash === hash) await ensure();
  if (row.hash !== hash || !signer || row.signed === 1) return sameVersion(row, hash);
  const sign = DB.prepare(SIGN).bind(row.id, row.version, hash, signer.key);
  await d1("sign_package", () => DB.batch([sign, pinFor(DB, row.id, row.version, hash, signer, Date.now())]));
  await checkPin(DB, row.id, signer);
  return sameVersion((await packageRow(DB, "theme", row.id, row.version)) ?? row, hash);
}

/**
 * Installs the theme document `bytes` (its files already stored): checked, stored as sent, then
 * its row (and, when signed, the key pin) in one batch. A document this call stored is removed
 * again when no row of that content ends up naming it; see `forget` for the race with an install
 * of the same content.
 */
async function install({ DB, MEDIA }, bytes, signer) {
  const doc = await checkedDocument(bytes);
  const { id, version, hash, ref } = doc;
  // The pin first: a pinned id is refused whether or not this version is installed.
  await checkPin(DB, id, signer);
  const r2 = (run) => run().catch((e) => {
    throw storage(ref.docKey, e?.message ?? e);
  });
  // The bytes as sent.
  const put = () => r2(() => MEDIA.put(ref.docKey, bytes, { httpMetadata: { contentType: "application/json" } }));
  const ensure = async () => {
    if ((await r2(() => MEDIA.head(ref.docKey))) === null) await put();
  };
  const existing = await packageRow(DB, "theme", id, version);
  if (existing) return again(DB, existing, hash, signer, ensure);
  const want = [...new Set(Object.values(doc.assets))].sort();
  const missing = await missingBlobs(MEDIA, want);
  if (missing.length) throw new Fail("package.incomplete", `${missing.length} file(s) not uploaded yet`, undefined, { missing });
  const had = (await r2(() => MEDIA.head(ref.docKey))) !== null;
  await put();
  const named = async () => (await packageRow(DB, "theme", id, version).catch(() => ({ hash })))?.hash === hash;
  // Removes the document this call stored when no row of this content names it. An install of
  // the same content may commit its row between the check and the delete: so the row is checked
  // again after the delete and the bytes put back if it came (the winner also checks its
  // document after its commit, below). A row that cannot be read counts as naming it.
  const forget = async () => {
    if (had || (await named())) return "";
    const gone = await MEDIA.delete(ref.docKey).then(() => "", (e) => `; the document ${ref.docKey} is left: ${e?.message ?? e}`);
    if (!gone && (await named())) await put();
    return gone;
  };
  const now = Date.now();
  const batch = [DB.prepare(INSERT).bind(id, version, hash, now, signer ? 1 : 0, signer?.key ?? null)];
  if (signer) batch.push(pinFor(DB, id, version, hash, signer, now));
  let ins;
  try {
    ins = (await DB.batch(batch))[0];
  } catch (e) {
    throw storage("insert_package", `${e?.message ?? e}${await forget()}`);
  }
  if (ins.meta.changes !== 1) {
    // Another install won the race: its row, or the key it pinned, decides.
    const row = await packageRow(DB, "theme", id, version);
    if (row?.hash === hash) return again(DB, row, hash, signer, ensure);
    const note = await forget();
    if (row) return sameVersion(row, hash);
    await checkPin(DB, id, signer);
    throw storage("insert_package", `row not written${note}`);
  }
  // A failed install of the same content may have deleted the document before this row
  // committed: put it back.
  await ensure();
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
