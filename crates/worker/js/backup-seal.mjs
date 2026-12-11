// Encrypted weekly backups (docs/decisions/2026-12-11-encrypted-backups.md): a part sealed for
// the owner's public key with WebCrypto (X25519, HKDF-SHA256, AES-256-GCM), byte for byte the
// format crates/cli/src/seal.rs reads and writes. The Worker can only lock: the private key
// never reaches it. A fixture each way pins the two (tools/worker-test/backup-seal.test.mjs).
// scripts/worker-entry ships this file with whole-line comments stripped.

export const MAGIC = new TextEncoder().encode("PLBENC1\n");
export const CHUNK = 64 * 1024;
const INFO = new TextEncoder().encode("plumblog backup v1");
const PREFIX = "plumblog-backup-public-1:";

const b64 = (s) => Uint8Array.from(atob(s.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));

/** The 32 raw bytes of a public key in its written form, or null. */
export function recipient(text) {
  if (typeof text !== "string" || !text.startsWith(PREFIX)) return null;
  try {
    const raw = b64(text.slice(PREFIX.length));
    return raw.length === 32 ? raw : null;
  } catch {
    return null;
  }
}

/** The first 8 bytes of the key's SHA-256, hex: what the manifest records. */
export async function fingerprint(raw) {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", raw));
  return [...d.slice(0, 8)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** 12-byte nonce and AAD of chunk `n`. */
export function chunkParams(n, last) {
  const iv = new Uint8Array(12);
  new DataView(iv.buffer).setBigUint64(4, BigInt(n));
  const aad = new Uint8Array(17);
  aad.set(MAGIC);
  new DataView(aad.buffer).setBigUint64(8, BigInt(n));
  aad[16] = last ? 1 : 0;
  return { name: "AES-GCM", iv, additionalData: aad, tagLength: 128 };
}

/** The AES key of a file from the shared secret's bits and both public keys. */
export async function fileKey(shared, eph, to, use) {
  const salt = new Uint8Array(64);
  salt.set(eph);
  salt.set(to, 32);
  const base = await crypto.subtle.importKey("raw", shared, "HKDF", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({ name: "HKDF", hash: "SHA-256", salt, info: INFO }, base, { name: "AES-GCM", length: 256 }, false, [use]);
}

/** `plain` (bytes) sealed for the raw public key `to`, with a fresh ephemeral key. */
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
