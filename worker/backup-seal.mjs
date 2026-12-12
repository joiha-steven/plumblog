
export const MAGIC = new TextEncoder().encode("PLBENC1\n");
export const CHUNK = 64 * 1024;
const INFO = new TextEncoder().encode("plumblog backup v1");
const PREFIX = "plumblog-backup-public-1:";

const b64 = (s) => Uint8Array.from(atob(s.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));

export function recipient(text) {
  if (typeof text !== "string" || !text.startsWith(PREFIX)) return null;
  try {
    const raw = b64(text.slice(PREFIX.length));
    return raw.length === 32 ? raw : null;
  } catch {
    return null;
  }
}

export async function fingerprint(raw) {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", raw));
  return [...d.slice(0, 8)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export function chunkParams(n, last) {
  const iv = new Uint8Array(12);
  new DataView(iv.buffer).setBigUint64(4, BigInt(n));
  const aad = new Uint8Array(17);
  aad.set(MAGIC);
  new DataView(aad.buffer).setBigUint64(8, BigInt(n));
  aad[16] = last ? 1 : 0;
  return { name: "AES-GCM", iv, additionalData: aad, tagLength: 128 };
}

export async function fileKey(shared, eph, to, use) {
  const salt = new Uint8Array(64);
  salt.set(eph);
  salt.set(to, 32);
  const base = await crypto.subtle.importKey("raw", shared, "HKDF", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({ name: "HKDF", hash: "SHA-256", salt, info: INFO }, base, { name: "AES-GCM", length: 256 }, false, [use]);
}

export async function seal(plain, to) {
  const s = crypto.subtle;
  const eph = await s.generateKey({ name: "X25519" }, true, ["deriveBits"]);
  const ephPub = new Uint8Array(await s.exportKey("raw", eph.publicKey));
  const pub = await s.importKey("raw", to, { name: "X25519" }, false, []);
  const shared = await s.deriveBits({ name: "X25519", public: pub }, eph.privateKey, 256);
  const key = await fileKey(shared, ephPub, to, "encrypt");
  const chunks = Math.max(1, Math.ceil(plain.length / CHUNK));
  const out = new Uint8Array(MAGIC.length + 32 + plain.length + chunks * 20);
  out.set(MAGIC);
  out.set(ephPub, MAGIC.length);
  let at = MAGIC.length + 32;
  for (let n = 0; n < chunks; n++) {
    const piece = plain.subarray(n * CHUNK, (n + 1) * CHUNK);
    const c = new Uint8Array(await s.encrypt(chunkParams(n, n === chunks - 1), key, piece));
    new DataView(out.buffer).setUint32(at, c.length);
    out.set(c, at + 4);
    at += 4 + c.length;
  }
  return out;
}
