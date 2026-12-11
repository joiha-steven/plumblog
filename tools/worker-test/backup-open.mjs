// Tests only: opens a file in the encrypted backup format (crates/worker/js/backup-seal.mjs,
// crates/cli/src/seal.rs) with WebCrypto, as `blog restore` does with RustCrypto: proof that
// both sides speak one format. The Worker itself never opens one: it has no private key.
import { CHUNK, MAGIC, chunkParams, fileKey } from "../../crates/worker/js/backup-seal.mjs";

/** The fixed test key pair (also crates/cli/tests/seal/mod.rs): secret bytes 1..=32. */
export const TEST_KEY = { d: "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA", x: "B6N8vBQgk8i3VdwbEOhstCY3StFqqFPtC9_AsrhtHHw" };
export const TEST_PUBLIC = `plumblog-backup-public-1:${TEST_KEY.x}`;

/** The plaintext of `bytes` sealed for `key` (`{d, x}`, base64url); throws on any damage. */
export async function open(bytes, key = TEST_KEY) {
  const s = crypto.subtle;
  bytes = new Uint8Array(bytes);
  if (!MAGIC.every((b, i) => bytes[i] === b)) throw new Error("not sealed");
  const priv = await s.importKey("jwk", { kty: "OKP", crv: "X25519", ...key }, { name: "X25519" }, false, ["deriveBits"]);
  const ephRaw = bytes.slice(MAGIC.length, MAGIC.length + 32);
  const eph = await s.importKey("raw", ephRaw, { name: "X25519" }, false, []);
  const shared = await s.deriveBits({ name: "X25519", public: eph }, priv, 256);
  const aes = await fileKey(shared, ephRaw, Buffer.from(key.x, "base64url"), "decrypt");
  const out = [];
  let at = MAGIC.length + 32;
  for (let n = 0; at < bytes.length; n++) {
    const len = new DataView(bytes.buffer, bytes.byteOffset).getUint32(at);
    const end = at + 4 + len;
    if (end > bytes.length) throw new Error("truncated");
    const p = new Uint8Array(await s.decrypt(chunkParams(n, end === bytes.length), aes, bytes.subarray(at + 4, end)));
    if (end < bytes.length && p.length !== CHUNK) throw new Error("short chunk before the last");
    out.push(p);
    at = end;
  }
  if (out.length === 0) throw new Error("truncated: no chunk");
  return Buffer.concat(out);
}
