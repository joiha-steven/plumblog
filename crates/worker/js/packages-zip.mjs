// Package zips (docs/decisions/2026-12-08-package-zip.md): the JS twin of crates/cli/src/package/
// (zip.rs, mod.rs), held to the same fixtures (crates/cli/tests/package-fixtures/, run by
// tools/package-test/zip.test.mjs). Pure: bytes in, `{ ok }` or `{ error: <reason> }` out, the
// reason names of the Rust `Reason`. Stored members only, so there is nothing to inflate.
import { parsePublicKey, keyIdHex, trustedField, verifyMinisig } from "./update-minisign.mjs";
import { parseSums, sumsGet, sha256Hex } from "./update-pack.mjs";

export const DOCUMENT = "package.json";
export const SUMS = "SHA256SUMS";
export const PUBLIC_KEY = "minisign.pub";
export const SIGNATURE = "SHA256SUMS.minisig";
export const MAX_ZIP = 25 * 1024 * 1024;
export const MAX_MEMBERS = 500;
// crates/model package_store MAX_THEME_UPLOAD.
export const MAX_DOCUMENT = 257 * 1024;

const LOCAL = 0x04034b50;
const CENTRAL = 0x02014b50;
const END = 0x06054b50;
// ignoreBOM: keep a leading BOM in the text, as Rust's from_utf8 does, so both refuse it.
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const isHash = (s) => /^[0-9a-f]{64}$/.test(s);
// serde_json's nesting limit: 127 levels pass, the 128th is refused.
const MAX_DEPTH = 127;
const wellFormed = (s) => (s.isWellFormed ? s.isWellFormed() : !/[\ud800-\udfff]/.test(s.replace(/[\ud800-\udbff][\udc00-\udfff]/g, "")));
// Members in name order, as Rust's BTreeMap holds them; names are ASCII by then, so UTF-16 order
// is byte order.
const sorted = (members) => [...members.keys()].sort().map((n) => [n, members.get(n)]);

/**
 * Whether any object in `text` (JSON that JSON.parse accepted) repeats a key, compared decoded
 * ("a" and "\u0061" are one key). JSON.parse keeps only the last value, so this must read the
 * text. Iterative: no recursion at any depth.
 */
export function repeatsKey(text) {
  const stack = []; // per open object: { keys: Set, wantKey } ; per array: null
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === "{") stack.push({ keys: new Set(), wantKey: true });
    else if (ch === "[") stack.push(null);
    else if (ch === "}" || ch === "]") stack.pop();
    else if (ch === "," && stack.at(-1)) stack.at(-1).wantKey = true;
    else if (ch === ":" && stack.at(-1)) stack.at(-1).wantKey = false;
    else if (ch === '"') {
      let j = i + 1;
      while (text[j] !== '"') j += text[j] === "\\" ? 2 : 1;
      const top = stack.at(-1);
      if (top && top.wantKey) {
        const key = JSON.parse(text.slice(i, j + 1));
        if (top.keys.has(key)) return true;
        top.keys.add(key);
      }
      i = j;
    }
  }
  return false;
}

/**
 * What serde_json would refuse in a parsed value: nesting past MAX_DEPTH, a lone surrogate, or a
 * number past f64 (JSON.parse makes it Infinity).
 */
function serdeWould(v) {
  const stack = [[v, 1]];
  while (stack.length) {
    const [x, depth] = stack.pop();
    if (typeof x === "string" && !wellFormed(x)) return true;
    if (typeof x === "number" && !Number.isFinite(x)) return true;
    if (x === null || typeof x !== "object") continue;
    if (depth > MAX_DEPTH) return true;
    for (const [k, y] of Object.entries(x)) {
      if (!wellFormed(k)) return true;
      stack.push([y, depth + 1]);
    }
  }
  return false;
}

class Refused extends Error {
  constructor(reason) {
    super(reason);
    this.reason = reason;
  }
}
const refuse = (reason) => {
  throw new Refused(reason);
};

const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[i] = c >>> 0;
  }
  return t;
})();
function crc32(b) {
  let c = 0xffffffff;
  for (const x of b) c = CRC_TABLE[(c ^ x) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/** The members in file order, as zip.rs `read` takes them. */
export function readZip(bytes) {
  if (bytes.length > MAX_ZIP) refuse("too_large");
  const end = bytes.length - 22;
  if (end < 0) refuse("not_zip");
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  const u16 = (at) => (at + 2 <= bytes.length ? v.getUint16(at, true) : refuse("layout"));
  const u32 = (at) => (at + 4 <= bytes.length ? v.getUint32(at, true) : refuse("layout"));
  if (u32(end) !== END) refuse("not_zip");
  const count = u16(end + 10);
  const [dirLen, dirAt] = [u32(end + 12), u32(end + 16)];
  if (u32(end + 4) !== 0 || u16(end + 8) !== count || u16(end + 20) !== 0 || dirAt + dirLen !== end) refuse("layout");
  if (count > MAX_MEMBERS) refuse("too_many");
  const out = [];
  let [p, at] = [dirAt, 0];
  for (let i = 0; i < count; i++) {
    if (p + 46 > bytes.length || u32(p) !== CENTRAL) refuse("layout");
    const [csize, size, offset] = [u32(p + 20), u32(p + 24), u32(p + 42)];
    if ([csize, size, offset].includes(0xffffffff)) refuse("zip64");
    if (u16(p + 8) !== 0) refuse("flags");
    if (u16(p + 10) !== 0) refuse("method");
    const [nlen, xlen, clen, crc] = [u16(p + 28), u16(p + 30), u16(p + 32), u32(p + 16)];
    if (csize !== size || xlen !== 0 || clen !== 0 || p + 46 + nlen > bytes.length) refuse("layout");
    const name = bytes.subarray(p + 46, p + 46 + nlen);
    p += 46 + nlen;
    if (offset !== at || at + 30 + nlen + size > bytes.length) refuse("layout");
    const same =
      u32(at) === LOCAL && u16(at + 6) === 0 && u16(at + 8) === 0 && u32(at + 14) === crc &&
      u32(at + 18) === size && u32(at + 22) === size && u16(at + 26) === nlen && u16(at + 28) === 0 &&
      bytes.subarray(at + 30, at + 30 + nlen).every((b, k) => b === name[k]);
    if (!same) refuse("layout");
    const body = bytes.subarray(at + 30 + nlen, at + 30 + nlen + size);
    if (crc32(body) !== crc) refuse("crc");
    at += 30 + nlen + size;
    let text;
    try {
      text = utf8.decode(name);
    } catch {
      refuse("name");
    }
    out.push([text, body]);
  }
  if (p !== end || at !== dirAt) refuse("layout");
  return out;
}

const signedMember = (n) => n !== SUMS && n !== PUBLIC_KEY && n !== SIGNATURE;

async function listed(members) {
  const raw = members.get(SUMS) ?? refuse("missing");
  let text;
  try {
    text = utf8.decode(raw);
  } catch {
    refuse("sums");
  }
  const sums = parseSums(text);
  if (sums.error) refuse("sums");
  for (const [name, bytes] of sorted(members)) {
    if (!signedMember(name)) continue;
    const want = sumsGet(sums.ok, name) ?? refuse("unlisted");
    if ((await sha256Hex(bytes)) !== want) refuse("hash");
  }
  if (sums.ok.some(([n]) => !signedMember(n) || !members.has(n))) refuse("unlisted");
}

/** mod.rs `document`: kind, id, version and the asset SHA-256s. */
function documentOf(bytes) {
  if (bytes.length > MAX_DOCUMENT) refuse("too_large");
  let v, text;
  try {
    text = utf8.decode(bytes);
    v = JSON.parse(text);
  } catch {
    refuse("document");
  }
  const obj = (x) => x !== null && typeof x === "object" && !Array.isArray(x);
  if (repeatsKey(text) || serdeWould(v)) refuse("document");
  if (!obj(v) || typeof v.id !== "string" || typeof v.version !== "string") refuse("document");
  if (v.kind !== undefined && v.kind !== "theme" && v.kind !== "plugin") refuse("document");
  if (v.assets !== undefined && !obj(v.assets)) refuse("document");
  const assets = Object.values(v.assets ?? {});
  if (assets.some((a) => typeof a !== "string")) refuse("document");
  return { kind: v.kind ?? "theme", id: v.id, version: v.version, assets: new Set(assets) };
}

async function signerOf(members, id, version) {
  const [key, sig] = [members.get(PUBLIC_KEY), members.get(SIGNATURE)];
  if (!key && !sig) return null;
  if (!key || !sig) refuse("half_signed");
  let keyText, sigText;
  try {
    keyText = utf8.decode(key);
  } catch {
    refuse("key");
  }
  const pk = parsePublicKey(keyText);
  if (pk.error) refuse("key");
  try {
    sigText = utf8.decode(sig);
  } catch {
    refuse("signature");
  }
  const checked = await verifyMinisig(pk.ok, sigText, members.get(SUMS));
  if (checked.error) refuse("signature");
  if (trustedField(checked.ok, "package") !== id || trustedField(checked.ok, "version") !== version) refuse("comment");
  // `key`: the Ed25519 key as lowercase hex, what a site pins (the id is the author's pick).
  const hex = [...pk.ok.key].map((b) => b.toString(16).padStart(2, "0")).join("");
  return { keyId: keyIdHex(pk.ok.keyId), publicKey: keyText, key: hex };
}

/**
 * Reads a package zip (bytes): `{ ok: { kind, id, version, document, files: Map<sha256, bytes>, signer:
 * { keyId, publicKey, key } | null } }` or `{ error: <reason> }`. Rules in mod.rs `read`'s order.
 */
export async function readPackage(bytes) {
  try {
    const members = new Map();
    for (const [name, body] of readZip(bytes)) {
      if (![DOCUMENT, SUMS, PUBLIC_KEY, SIGNATURE].includes(name) && !isHash(name)) refuse("name");
      if (members.has(name)) refuse("duplicate");
      members.set(name, body);
    }
    await listed(members);
    const doc = members.get(DOCUMENT) ?? refuse("missing");
    const { kind, id, version, assets } = documentOf(doc);
    const files = new Map();
    for (const [name, body] of sorted(members)) {
      if (!isHash(name)) continue;
      if ((await sha256Hex(body)) !== name) refuse("hash");
      if (!assets.has(name)) refuse("asset_extra");
      files.set(name, body);
    }
    if ([...assets].some((a) => !files.has(a))) refuse("asset_missing");
    const signer = await signerOf(members, id, version);
    return { ok: { kind, id, version, document: doc, files, signer } };
  } catch (e) {
    if (e instanceof Refused) return { error: e.reason };
    throw e;
  }
}
