// minisign keys and signatures for the admin updater, the JS twin of crates/release
// `minisign` and `base64` (decision 2026-12-07-update-js): legacy `Ed` only, both Ed25519
// checks run with WebCrypto. The shared fixtures (crates/release/fixtures) hold both to the
// same verdicts. Fallible functions return `{ ok }` or `{ error, ... }`, never throw.

const UNTRUSTED = "untrusted comment: ";
const TRUSTED = "trusted comment: ";
export const PLACEHOLDER = "PLACEHOLDER";

// Rust's `str::trim`: Unicode White_Space (JS `trim` differs: it drops U+FEFF, keeps U+0085).
const WS = "[\\t\\n\\v\\f\\r \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+";
const TRIM = new RegExp(`^${WS}|${WS}$`, "g");
export const rustTrim = (s) => s.replace(TRIM, "");

// Rust's `str::lines`: split on `\n`, drop one `\r` before it; a bare `\r` at the very end stays.
export function rustLines(text) {
  const out = [];
  let start = 0;
  while (start < text.length) {
    const nl = text.indexOf("\n", start);
    if (nl < 0) {
      out.push(text.slice(start));
      break;
    }
    out.push(text.slice(start, nl > start && text[nl - 1] === "\r" ? nl - 1 : nl));
    start = nl + 1;
  }
  return out;
}

const ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/** Standard padded base64, one spelling per value (crates/release base64::decode): `Uint8Array` or null. */
export function b64decode(text) {
  const s = rustTrim(text);
  if (!s || s.length % 4) return null;
  const body = s.replace(/=+$/, "");
  if (s.length - body.length > 2 || body.length % 4 === 1) return null;
  const out = new Uint8Array(Math.floor((body.length * 3) / 4));
  let o = 0;
  for (let i = 0; i < body.length; i += 4) {
    const chunk = body.slice(i, i + 4);
    let n = 0;
    for (let j = 0; j < chunk.length; j++) {
      const v = ALPHABET.indexOf(chunk[j]);
      if (v < 0) return null;
      n |= v << (18 - 6 * j);
    }
    const keep = chunk.length - 1;
    const bytes = [(n >>> 16) & 255, (n >>> 8) & 255, n & 255];
    // The bits below the last kept byte must be zero.
    if (bytes.slice(keep).some((b) => b !== 0)) return null;
    for (let k = 0; k < keep; k++) out[o++] = bytes[k];
  }
  return out;
}

export function b64encode(bytes) {
  let s = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    const chars = Math.min(4, bytes.length - i + 1);
    for (let j = 0; j < 4; j++) s += j < chars ? ALPHABET[(n >>> (18 - 6 * j)) & 63] : "=";
  }
  return s;
}

/** minisign prints key ids as the little-endian u64 in uppercase hex. */
export const keyIdHex = (id) => [...id].reverse().map((b) => b.toString(16).padStart(2, "0")).join("").toUpperCase();

const isAlg = (raw, a, b) => raw[0] === a && raw[1] === b;
const LEGACY = [0x45, 0x64]; // "Ed"
const PREHASHED = [0x45, 0x44]; // "ED": BLAKE2b prehash, not supported

/** A minisign public key file (or its base64 line): `{ ok: { keyId, key } }`. */
export function parsePublicKey(text) {
  const line = rustLines(text).map(rustTrim).find((l) => l && !l.startsWith(UNTRUSTED));
  if (line === undefined) return { error: "key_malformed", reason: "empty" };
  if (line === PLACEHOLDER) return { error: "key_placeholder" };
  const raw = b64decode(line);
  if (!raw) return { error: "key_malformed", reason: "not base64" };
  if (raw.length !== 42) return { error: "key_malformed", reason: "wrong length" };
  if (!isAlg(raw, ...LEGACY)) return { error: "key_malformed", reason: "not an Ed25519 key" };
  return { ok: { keyId: raw.slice(2, 10), key: raw.slice(10) } };
}

/** A legacy `.minisig`; the shape is checked before the algorithm, as minisign does. */
export function parseSignature(text) {
  const bad = (malformed) => ({ error: "malformed", malformed });
  const lines = rustLines(text);
  if (!lines.length) return bad("empty");
  if (!lines[0].startsWith(UNTRUSTED)) return bad("no_comment_line");
  const sig = lines.length > 1 ? b64decode(lines[1]) : null;
  if (!sig) return bad("not_base64");
  if (sig.length !== 74) return bad("wrong_length");
  if (lines.length < 3 || !lines[2].startsWith(TRUSTED)) return bad("no_trusted_comment");
  const global = lines.length > 3 ? b64decode(lines[3]) : null;
  if (!global) return bad("global_not_base64");
  if (global.length !== 64) return bad("global_wrong_length");
  if (isAlg(sig, ...PREHASHED)) return { error: "prehashed" };
  if (!isAlg(sig, ...LEGACY)) return bad("unknown_algorithm");
  return {
    ok: { keyId: sig.slice(2, 10), signature: sig.slice(10), trustedComment: lines[2].slice(TRUSTED.length), global },
  };
}

async function ed25519(key, message, signature) {
  try {
    const k = await crypto.subtle.importKey("raw", key, { name: "Ed25519" }, false, ["verify"]);
    return await crypto.subtle.verify({ name: "Ed25519" }, k, signature, message);
  } catch {
    // A key WebCrypto refuses verifies nothing, as ring answers for it.
    return false;
  }
}

/**
 * Verifies `minisig` over `data` (Uint8Array) with `publicKey` (`parsePublicKey`'s `ok`):
 * the file signature, then the global signature over signature || trusted comment.
 * `{ ok: trustedComment }`, or `{ error: "malformed" | "prehashed" | "key_mismatch" | "invalid" }`.
 */
export async function verifyMinisig(publicKey, minisig, data) {
  const parsed = parseSignature(minisig);
  if (parsed.error) return parsed;
  const sig = parsed.ok;
  const want = keyIdHex(publicKey.keyId);
  const got = keyIdHex(sig.keyId);
  if (want !== got) return { error: "key_mismatch", want, got };
  const comment = new TextEncoder().encode(sig.trustedComment);
  const signed = new Uint8Array(64 + comment.length);
  signed.set(sig.signature);
  signed.set(comment, 64);
  const ok =
    (await ed25519(publicKey.key, data, sig.signature)) && (await ed25519(publicKey.key, signed, sig.global));
  return ok ? { ok: sig.trustedComment } : { error: "invalid" };
}

/** The value of `name` in a tab-separated `key:value` trusted comment, if exactly once; else null. */
export function trustedField(comment, name) {
  const found = comment
    .split("\t")
    .filter((f) => f.includes(":"))
    .map((f) => [f.slice(0, f.indexOf(":")), f.slice(f.indexOf(":") + 1)])
    .filter(([k]) => k === name);
  return found.length === 1 ? found[0][1] : null;
}
