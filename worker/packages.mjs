
export const API = 1;
export const THEME_API = 2;
export const THEME_API_POOL = 3;
export const MAX_DOCUMENT = 262144;
export const MAX_THEME_UPLOAD = 263168;
export const MAX_FILE_BYTES = 26214400;
export const PREFIX = "packages/";
export const BLOBS = PREFIX + "blobs/";
export const MAX_LIST_PAGES = 30;
export const MAX_ROWS = 500;
export const MAX_PART = 40;
export const U64_MAX = 18446744073709551615n;



export const isHex = (s, n) => typeof s === "string" && s.length === n && /^[0-9a-f]*$/.test(s);
export const isSha256 = (s) => isHex(s, 64);

const numeric = (s) => /^[0-9]+$/.test(s);
const number = (s) => numeric(s) && !(s.length > 1 && s[0] === "0") && BigInt(s) <= U64_MAX;
const identifiers = (s, noLeadingZero) =>
  s.split(".").every((id) => /^[0-9A-Za-z-]+$/.test(id) && !(noLeadingZero && numeric(id) && id.length > 1 && id[0] === "0"));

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
export function packageId(s) {
  if (typeof s !== "string") return null;
  const i = s.indexOf("/");
  if (i < 0) return null;
  const author = s.slice(0, i);
  const name = s.slice(i + 1);
  return part(author) && part(name) ? { author, name } : null;
}

export function packageRef(kind, id, version, hash) {
  const hash16 = typeof hash === "string" ? hash.slice(0, 16) : "";
  if (!KINDS.includes(kind) || !packageId(id) || !isVersion(version) || !isHex(hash16, 16)) return null;
  return { value: `${id}@${version}#${hash16}`, docKey: `${PREFIX}${kind}/${id}/${version}-${hash16}.json` };
}
export const themeRef = (id, version, hash) => packageRef("theme", id, version, hash);

export const utf8 = new TextEncoder();
export const plainObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);


const ASSETS_PREFIX = "/_pkg/";
const KINDS = ["theme", "plugin"];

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

export function parseAssetPath(path) {
  if (!path.startsWith(ASSETS_PREFIX)) return null;
  const [kind, ...rest] = path.slice(ASSETS_PREFIX.length).split("/");
  if (!KINDS.includes(kind)) return null;
  const parts = rest;
  if (parts.length < 4) return null;
  const [author, name, at] = parts;
  const dash = at.lastIndexOf("-");
  if (dash < 0) return null;
  const [version, hash16] = [at.slice(0, dash), at.slice(dash + 1)];
  if (!isHex(hash16, 16)) return null;
  const ref = packageRef(kind, `${author}/${name}`, version, hash16);
  if (!ref) return null;
  const file = [];
  for (const seg of parts.slice(3)) {
    const d = percentDecode(seg);
    if (d === null || d === "" || d === "." || d === ".." || d.includes("\\") || d.includes("/")) return null;
    file.push(d);
  }
  return { kind, id: `${author}/${name}`, version, docKey: ref.docKey, hash16, file: file.join("/") };
}

const TYPES = {
  html: "text/html", htm: "text/html", css: "text/css", js: "application/javascript", mjs: "application/javascript",
  json: "application/json", map: "application/json", webmanifest: "application/manifest+json", txt: "text/plain",
  xml: "application/xml", svg: "image/svg+xml", png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif",
  webp: "image/webp", avif: "image/avif", ico: "image/x-icon", woff2: "font/woff2", woff: "font/woff", ttf: "font/ttf",
  wasm: "application/wasm",
};
export function contentType(path) {
  const dot = path.lastIndexOf(".");
  const ext = dot < 0 ? "" : path.slice(dot + 1).replace(/[A-Z]/g, (c) => c.toLowerCase());
  return Object.hasOwn(TYPES, ext) ? TYPES[ext] : null;
}

const DOCS = new Map();
const KEEP_DOCS = 4;

async function assetsOf(MEDIA, docKey, hash16) {
  if (DOCS.has(docKey)) return DOCS.get(docKey);
  const obj = await MEDIA.get(docKey);
  if (!obj) return null;
  if (obj.size > MAX_DOCUMENT) throw new Error(`${docKey}: ${obj.size} bytes, over ${MAX_DOCUMENT}`);
  const doc = JSON.parse(await obj.text());
  if (!isSha256(doc?.hash) || !doc.hash.startsWith(hash16)) throw new Error(`${docKey}: hash ${doc?.hash} is not ${hash16}`);
  const assets = plainObject(doc.assets) ? doc.assets : {};
  if (DOCS.size >= KEEP_DOCS) DOCS.delete(DOCS.keys().next().value);
  DOCS.set(docKey, assets);
  return assets;
}

const notFound = () => new Response(null, { status: 404 });
const IMMUTABLE = "public, max-age=31536000, immutable";

const esc = (v) => String(v).replaceAll("\\", "\\\\").replaceAll("\n", "\\n").replaceAll("\t", "\\t");
const LOG_MISSING = "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) SELECT ?1, ?2, 'package.file_missing', NULL, NULL, ?3 WHERE NOT EXISTS (SELECT 1 FROM system_log WHERE kind = 'package.file_missing' AND detail = ?3)";

async function logMissingFile(DB, rid, at) {
  const id = /^[A-Za-z0-9-]{1,64}$/.test(rid ?? "") ? rid : crypto.randomUUID();
  const detail = `${esc(`${at.id} ${at.version}`)}\nkind\t${esc(at.kind)}\nhash\t${esc(at.hash16)}\npath\t${esc(at.file)}`;
  await DB.prepare(LOG_MISSING).bind(Date.now(), id, detail).run();
}

const MISSING = new Set();

export async function serveAsset(req, url, env, ctx) {
  const at = parseAssetPath(url.pathname);
  if (!at) return notFound();
  const key = url.origin + url.pathname;
  const cache = globalThis.caches?.default;
  const hit = await cache?.match(key).catch(() => undefined);
  let res;
  if (hit) {
    res = new Response(hit.body, hit);
    res.headers.set("cache-control", IMMUTABLE);
    res.headers.set("access-control-allow-origin", "*");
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
      "access-control-allow-origin": "*",
      "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'; sandbox",
      etag: `"${sha}"`,
    };
    if (req.headers.get("if-none-match") === headers.etag) return new Response(null, { status: 304, headers });
    const obj = await env.MEDIA.get(BLOBS + sha);
    if (!obj) {
      console.warn(`${at.kind}.package_file_missing doc=${at.docKey} path=${at.file} sha=${sha}`);
      const k = at.docKey + "/" + at.file;
      if (!MISSING.has(k)) {
        MISSING.add(k);
        const rid = req.headers.get("cf-ray");
        ctx.waitUntil(logMissingFile(env.DB, rid, at).catch((e) => (MISSING.delete(k), console.warn(`package.file_missing log failed: ${e?.message ?? e}`))));
      }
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
