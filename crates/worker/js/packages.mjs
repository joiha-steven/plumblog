// The packages admin API (docs/ARCHITECTURE.md, Theme and plugin packages; issue #456): file
// upload, theme install, activation and the list; and an installed theme's files under
// /_pkg/theme/ (`serveAsset`, called by entry.mjs). A module of its own, loaded only for these
// paths, so the wasm keeps just the reader path (document load, render).
// The wasm routes the request and checks the owner, `theme.manage` and CSRF first; this module
// gets plain values, never a cookie or a token.
// Rules shared with Rust (ids, versions, the api range, the theme hash) are pinned by
// crates/model/tests/package-cases.json, which Rust tests and tools/worker-test/packages-js.test.mjs
// both read; the constants below are pinned by crates/render/tests/packages_js.rs.
// scripts/worker-entry ships this file with whole-line comments stripped.

// crates/render/src/contract.rs API: the core contract number a theme's `api` range must include.
const API = 1;
// crates/render/src/pushed.rs THEME_API: the theme document shape.
const THEME_API = 2;
// crates/render/src/pushed.rs MAX_DOCUMENT: the largest document the reader parses.
const MAX_DOCUMENT = 262144;
// crates/model/src/package_store.rs MAX_THEME_UPLOAD: the document plus its `id`.
const MAX_THEME_UPLOAD = 263168;
// crates/model/src/package_store.rs MAX_FILE_BYTES: one package file.
const MAX_FILE_BYTES = 26214400;
// crates/model/src/package_store.rs PREFIX: every package object in R2.
const PREFIX = "packages/";
const BLOBS = PREFIX + "blobs/";
// R2 list calls an install may spend finding its files: 30,000 stored files.
const MAX_LIST_PAGES = 30;
// Rows a list answers at most: far more than a site keeps.
const MAX_ROWS = 500;
// crates/model/src/package.rs MAX_PART: an id's author or name.
const MAX_PART = 40;
const U64_MAX = 18446744073709551615n;

const COLUMNS = "kind, id, version, hash, status, installed_at";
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

// The API's error codes and statuses (crates/model/src/lib.rs, crates/worker/src/api/mod.rs).
const CODES = {
  "input.invalid": 400,
  "package.invalid": 400,
  "store.not_found": 404,
  "store.conflict": 409,
  "package.incomplete": 409,
  "api.body_too_large": 413,
  "store.failed": 500,
  internal: 500,
};

class Fail extends Error {
  constructor(code, detail, field) {
    super(detail);
    this.code = code;
    this.field = field;
  }
}
const invalid = (field, why) => new Fail("input.invalid", `${field}: ${why}`, field);
const packageInvalid = (detail) => new Fail("package.invalid", detail);
const storage = (what, e) => new Fail("store.failed", `${what}: ${e}`);

const json = (status, value, headers = {}) =>
  new Response(JSON.stringify(value), { status, headers: { "content-type": "application/json", ...headers } });

// --- Rules shared with Rust ---------------------------------------------------------------

const isHex = (s, n) => typeof s === "string" && s.length === n && /^[0-9a-f]*$/.test(s);
/** crates/model/src/package_store.rs is_sha256. */
export const isSha256 = (s) => isHex(s, 64);

const numeric = (s) => /^[0-9]+$/.test(s);
const number = (s) => numeric(s) && !(s.length > 1 && s[0] === "0") && BigInt(s) <= U64_MAX;
const identifiers = (s, noLeadingZero) =>
  s.split(".").every((id) => /^[0-9A-Za-z-]+$/.test(id) && !(noLeadingZero && numeric(id) && id.length > 1 && id[0] === "0"));

/** crates/model/src/package.rs Version::parse: strict semver 2.0.0. */
export function isVersion(s) {
  if (typeof s !== "string") return false;
  const plus = s.indexOf("+");
  const rest = plus < 0 ? s : s.slice(0, plus);
  const build = plus < 0 ? null : s.slice(plus + 1);
  const dash = rest.indexOf("-");
  const core = dash < 0 ? rest : rest.slice(0, dash);
  const pre = dash < 0 ? null : rest.slice(dash + 1);
  const nums = core.split(".");
  return (
    nums.length === 3 &&
    nums.every(number) &&
    (pre === null || identifiers(pre, true)) &&
    (build === null || identifiers(build, false))
  );
}

const part = (s) => s.length <= MAX_PART && /^[a-z0-9][a-z0-9-]*$/.test(s);
/** crates/model/src/package.rs PackageId::parse: `<author>/<name>`, or null. */
export function packageId(s) {
  if (typeof s !== "string") return null;
  const i = s.indexOf("/");
  if (i < 0) return null;
  const author = s.slice(0, i);
  const name = s.slice(i + 1);
  return part(author) && part(name) ? { author, name } : null;
}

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

/** crates/model/src/package_store.rs ThemeRef::new(..).value(), or null. */
export function themeRef(id, version, hash) {
  const hash16 = typeof hash === "string" ? hash.slice(0, 16) : "";
  if (!packageId(id) || !isVersion(version) || !isHex(hash16, 16)) return null;
  return { value: `${id}@${version}#${hash16}`, docKey: `${PREFIX}theme/${id}/${version}-${hash16}.json` };
}

const utf8 = new TextEncoder();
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
const plainObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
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

// --- Installed theme files (/_pkg/theme/) ----------------------------------------------------

// crates/model/src/package_store.rs THEME_ASSETS_PREFIX.
const THEME_ASSETS_PREFIX = "/_pkg/theme/";

// crates/model/src/package_store.rs percent_decode: `%` and two characters u8::from_str_radix
// takes (it allows a leading `+`), the result UTF-8.
function percentDecode(s) {
  const out = [];
  for (let i = 0; i < s.length; ) {
    if (s[i] === "%") {
      const h = s.slice(i + 1, i + 3);
      if (!/^(\+[0-9a-fA-F]|[0-9a-fA-F]{2})$/.test(h)) return null;
      out.push(parseInt(h, 16));
      i += 3;
    } else {
      const c = s.codePointAt(i);
      const ch = String.fromCodePoint(c);
      out.push(...utf8.encode(ch));
      i += ch.length;
    }
  }
  try {
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(new Uint8Array(out));
  } catch {
    return null;
  }
}

/** crates/model/src/package_store.rs ThemeRef::parse_asset_path: `{docKey, hash16, file}`, or null. */
export function parseAssetPath(path) {
  if (!path.startsWith(THEME_ASSETS_PREFIX)) return null;
  const parts = path.slice(THEME_ASSETS_PREFIX.length).split("/");
  if (parts.length < 4) return null;
  const [author, name, at] = parts;
  const dash = at.lastIndexOf("-");
  if (dash < 0) return null;
  const [version, hash16] = [at.slice(0, dash), at.slice(dash + 1)];
  if (!isHex(hash16, 16)) return null;
  const ref = themeRef(`${author}/${name}`, version, hash16);
  if (!ref) return null;
  const file = [];
  for (const seg of parts.slice(3)) {
    const d = percentDecode(seg);
    if (d === null || d === "" || d === "." || d === ".." || d.includes("\\") || d.includes("/")) return null;
    file.push(d);
  }
  return { docKey: ref.docKey, hash16, file: file.join("/") };
}

// crates/model/src/package_store.rs content_type; unknown is application/octet-stream.
const TYPES = {
  html: "text/html", htm: "text/html", css: "text/css", js: "application/javascript", mjs: "application/javascript",
  json: "application/json", map: "application/json", webmanifest: "application/manifest+json", txt: "text/plain",
  xml: "application/xml", svg: "image/svg+xml", png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif",
  webp: "image/webp", avif: "image/avif", ico: "image/x-icon", woff2: "font/woff2", woff: "font/woff", ttf: "font/ttf",
  wasm: "application/wasm",
};
/** The content type of `path` by extension, or null when unknown. */
export function contentType(path) {
  const dot = path.lastIndexOf(".");
  const ext = dot < 0 ? "" : path.slice(dot + 1).replace(/[A-Z]/g, (c) => c.toLowerCase());
  return Object.hasOwn(TYPES, ext) ? TYPES[ext] : null;
}

// The `assets` maps of the last documents read (path below assets/ to SHA-256), so a page's
// fonts and scripts cost one R2 read for the document, not one each. Bounded: a rollback
// keeps two versions in use, a few more cover requests that overlap an activation.
const DOCS = new Map();
const KEEP_DOCS = 4;

async function assetsOf(MEDIA, docKey, hash16) {
  if (DOCS.has(docKey)) return DOCS.get(docKey);
  const obj = await MEDIA.get(docKey);
  if (!obj) return null;
  if (obj.size > MAX_DOCUMENT) throw new Error(`${docKey}: ${obj.size} bytes, over ${MAX_DOCUMENT}`);
  const doc = JSON.parse(await obj.text());
  // The key names the hash; a document under another one's key is not this theme.
  if (!isSha256(doc?.hash) || !doc.hash.startsWith(hash16)) throw new Error(`${docKey}: hash ${doc?.hash} is not ${hash16}`);
  const assets = plainObject(doc.assets) ? doc.assets : {};
  if (DOCS.size >= KEEP_DOCS) DOCS.delete(DOCS.keys().next().value);
  DOCS.set(docKey, assets);
  return assets;
}

const notFound = () => new Response(null, { status: 404 });
const IMMUTABLE = "public, max-age=31536000, immutable";

/**
 * `GET|HEAD /_pkg/theme/<author>/<name>/<version>-<hash16>/<path>`: a file the document lists
 * under `assets`, from its blob, and nothing else under the prefix, so no URL reads an
 * arbitrary R2 key. The bytes behind a URL never change: cached for a year, at the edge too
 * (a Worker answer's Cache-Control alone does not put it in the CDN cache on workers.dev).
 */
export async function serveAsset(req, url, env, ctx) {
  const at = parseAssetPath(url.pathname);
  if (!at) return notFound();
  const key = url.origin + url.pathname;
  const cache = globalThis.caches?.default;
  const hit = await cache?.match(key).catch(() => undefined);
  let res;
  if (hit) {
    res = new Response(hit.body, hit);
    // The Cache API answers with the zone's Browser Cache TTL; the bytes never change.
    res.headers.set("cache-control", IMMUTABLE);
  } else {
    let assets;
    try {
      assets = await assetsOf(env.MEDIA, at.docKey, at.hash16);
    } catch (e) {
      console.warn(`theme.package_asset_failed path=${url.pathname} detail=${e?.message ?? e}`);
      return notFound();
    }
    const sha = assets && Object.hasOwn(assets, at.file) ? assets[at.file] : null;
    if (!isSha256(sha)) return notFound();
    const headers = {
      "content-type": contentType(at.file) ?? "application/octet-stream",
      "x-content-type-options": "nosniff",
      "cache-control": IMMUTABLE,
      // An SVG or HTML file opened directly runs nothing and frames nothing.
      "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'; sandbox",
      etag: `"${sha}"`,
    };
    if (req.headers.get("if-none-match") === headers.etag) return new Response(null, { status: 304, headers });
    const obj = await env.MEDIA.get(BLOBS + sha);
    if (!obj) {
      console.warn(`theme.package_file_missing doc=${at.docKey} path=${at.file} sha=${sha}`);
      return notFound();
    }
    res = new Response(obj.body, { headers });
    if (cache && req.method === "GET") {
      const [a, b] = res.body.tee();
      ctx.waitUntil(cache.put(key, new Response(b, res)).catch((e) => console.warn(`packages: cache store failed: ${e}`)));
      res = new Response(a, res);
    }
  }
  if (req.headers.get("if-none-match") === res.headers.get("etag")) return new Response(null, { status: 304, headers: res.headers });
  return req.method === "HEAD" ? new Response(null, res) : res;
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

const rowJson = (r) => ({ kind: r.kind, id: r.id, version: r.version, hash: r.hash, status: r.status, installed_at: r.installed_at });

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

// The wasm writes the system log line (one store, one format): this header names it, and
// the wasm removes it before the answer leaves.
const logged = (action, subject) => ({ "x-plumblog-syslog": JSON.stringify({ action, subject }) });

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
  if (row.hash === hash) return json(201, rowJson(row));
  throw new Fail("store.conflict", `${row.id}@${row.version} is installed with other content; give the new one another version`);
}

async function blobPut({ params }, { MEDIA }, body) {
  const sha = typeof params?.sha === "string" ? params.sha : "";
  if (!isSha256(sha)) throw invalid("sha", "64 lowercase hex digits");
  const bytes = await readCapped(body, MAX_FILE_BYTES);
  const got = await sha256(bytes);
  if (got !== sha) throw packageInvalid(`the body's SHA-256 is ${got}, not ${sha}; nothing was stored`);
  const key = BLOBS + sha;
  const r2 = (run) => run().catch((e) => {
    throw storage(key, e?.message ?? e);
  });
  // Bytes already stored are not written again: the key names them.
  if (await r2(() => MEDIA.head(key))) return new Response(null, { status: 204 });
  await r2(() => MEDIA.put(key, bytes, { httpMetadata: { contentType: "application/octet-stream" } }));
  return new Response(null, { status: 204 });
}

async function themePost(_input, { DB, MEDIA }, body) {
  const bytes = await readCapped(body, MAX_THEME_UPLOAD);
  const doc = await checkedDocument(bytes);
  const { id, version, hash, ref } = doc;
  const existing = await packageRow(DB, "theme", id, version);
  if (existing) return sameVersion(existing, hash);
  const want = [...new Set(Object.values(doc.assets))].sort();
  const missing = await missingBlobs(MEDIA, want);
  if (missing.length) return json(409, { error: "package.incomplete", missing });
  // The bytes as sent.
  await MEDIA.put(ref.docKey, bytes, { httpMetadata: { contentType: "application/json" } }).catch((e) => {
    throw storage(ref.docKey, e?.message ?? e);
  });
  const ins = await d1("insert_package", () =>
    DB.prepare("INSERT INTO packages (kind, id, version, hash, status, installed_at) VALUES (?1, ?2, ?3, ?4, 'installed', ?5) ON CONFLICT DO NOTHING")
      .bind("theme", id, version, hash, Date.now())
      .run(),
  );
  if (ins.meta.changes !== 1) {
    // Another install of this version won the race; its row decides.
    const row = await packageRow(DB, "theme", id, version);
    if (!row) throw storage("insert_package", "row vanished");
    return sameVersion(row, hash);
  }
  const row = await packageRow(DB, "theme", id, version);
  if (!row) throw storage("package", "row missing after insert");
  return json(201, rowJson(row), logged("install", ref.value));
}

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
  return json(200, await listJson(DB), logged("activate", subject));
}

const ROUTES = {
  list: async (_input, { DB }) => json(200, await listJson(DB)),
  blob_put: blobPut,
  theme_post: themePost,
  activate,
};

/**
 * `input`: `{route, params, json, rid}`; `bindings`: `{DB, MEDIA}`; `body`: the request body
 * (a stream or bytes) for blob_put and theme_post. Answers as the API does: the same statuses,
 * shapes and error codes, with one log line per failure.
 */
export async function handle(input, bindings, body) {
  const run = ROUTES[input?.route];
  try {
    if (!run) throw new Fail("internal", `packages: unknown route ${JSON.stringify(input?.route)}`);
    return await run(input, bindings, body);
  } catch (e) {
    const f = e instanceof Fail ? e : new Fail("internal", `packages: ${e?.stack ?? e}`);
    const status = CODES[f.code];
    const line = `[${input?.rid ?? "-"}] packages ${input?.route} -> ${status} ${f.code}: ${f.message}`;
    (status >= 500 ? console.error : console.warn)(line);
    return json(status, f.field === undefined ? { error: f.code } : { error: f.code, field: f.field });
  }
}
